use crate::config::Settings;
use crate::engine::world_dm::PostMarginalia;
use crate::metrics::Metrics;
use crate::models::Post;
use crate::utils::{is_generic_title, json_loads_or, normalize_title, utcnow_nanos};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::warn;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct PublishResult {
    pub success: bool,
    pub url: Option<String>,
    pub detail: String,
}

#[derive(Clone)]
pub struct HugoPublisher {
    settings: Settings,
    metrics: Metrics,
    lock: Arc<Mutex<()>>,
}

impl HugoPublisher {
    pub fn new(settings: Settings, metrics: Metrics) -> Self {
        Self {
            settings,
            metrics,
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn read_build_status(&self) -> Value {
        let path = &self.settings.build_status_file;
        if !path.exists() {
            return json!({"status": "warning", "detail": "build_status_missing"});
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return json!({"status": "warning", "detail": "build_status_unreadable"});
        };
        let Ok(payload) = serde_json::from_str::<Value>(&raw) else {
            return json!({"status": "warning", "detail": "build_status_invalid_json"});
        };
        let status = payload
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let signal = payload.get("signal").and_then(Value::as_str).unwrap_or("");
        let built_at = payload
            .get("built_at")
            .and_then(Value::as_str)
            .unwrap_or("");
        match status {
            "ok" => json!({"status": "ok", "built_at": built_at, "signal": signal}),
            "running" => {
                json!({"status": "warning", "detail": "hugo_build_running", "built_at": built_at, "signal": signal})
            }
            "error" => json!({
                "status": "error",
                "detail": payload.get("error").and_then(Value::as_str).unwrap_or("hugo_build_failed"),
                "built_at": built_at,
                "signal": signal,
            }),
            _ => json!({"status": "warning", "detail": "build_status_unknown", "signal": signal}),
        }
    }

    pub fn health_check(&self) -> bool {
        self.settings.hugo_post_dir().exists()
    }

    /// Atomic publish with unique monotonic build signal AND rollback on build failure/timeout!
    pub async fn publish(&self, post: &Post) -> PublishResult {
        self.publish_with_marginalia(post, &[]).await
    }

    /// Renders pure-Markdown「纸背补记」marginalia notes at the bottom of the post without mutating `posts.content_markdown`.
    pub async fn publish_with_marginalia(
        &self,
        post: &Post,
        marginalia: &[PostMarginalia],
    ) -> PublishResult {
        let _guard = self.lock.lock().await;
        let posts_dir = self.settings.hugo_post_dir();
        if let Err(e) = fs::create_dir_all(&posts_dir) {
            return PublishResult {
                success: false,
                url: None,
                detail: format!("mkdir failed: {e}"),
            };
        }

        let safe_slug = sanitize_filename_slug(&post.slug);
        if safe_slug.is_empty() {
            return PublishResult {
                success: false,
                url: None,
                detail: "invalid_post_slug".to_string(),
            };
        }
        let filepath = posts_dir.join(format!("{safe_slug}.md"));
        let prev_bytes = fs::read(&filepath).ok();

        let markdown = render_hugo_markdown_with_marginalia(post, marginalia);
        let tmp_path = posts_dir.join(format!(".{safe_slug}.{}.tmp", Uuid::new_v4()));
        if let Err(e) = fs::write(&tmp_path, markdown.as_bytes()) {
            return PublishResult {
                success: false,
                url: None,
                detail: format!("temp write failed: {e}"),
            };
        }
        if let Err(e) = fs::rename(&tmp_path, &filepath) {
            let _ = fs::remove_file(&tmp_path);
            return PublishResult {
                success: false,
                url: None,
                detail: format!("atomic rename failed: {e}"),
            };
        }

        let signal = unique_signal();
        if let Err(e) = write_signal(&self.settings.build_signal_file, &signal) {
            rollback_file(&filepath, prev_bytes);
            return PublishResult {
                success: false,
                url: None,
                detail: format!("signal write failed: {e}"),
            };
        }

        self.metrics.incr("hugo.publish_requests");
        self.metrics.note_event("hugo.last_signal", signal.clone());

        let (ok, detail) = self.wait_for_build(&signal, 60).await;
        if !ok {
            // FIX (P1-7): Roll back markdown so failed builds NEVER leave orphan draft:false files!
            rollback_file(&filepath, prev_bytes);
            self.metrics.incr("hugo.publish_failures");
            // Trigger clean rebuild if we restored/removed a file.
            let cleanup_signal = unique_signal();
            let _ = write_signal(&self.settings.build_signal_file, &cleanup_signal);
            return PublishResult {
                success: false,
                url: None,
                detail,
            };
        }

        self.metrics.incr("hugo.publish_success");
        PublishResult {
            success: true,
            url: Some(format!("/posts/{safe_slug}/")),
            detail: filepath.to_string_lossy().to_string(),
        }
    }

    pub async fn unpublish(&self, slug: &str) -> Result<bool, String> {
        let _guard = self.lock.lock().await;
        let safe_slug = sanitize_filename_slug(slug);
        if safe_slug.is_empty() {
            return Ok(false);
        }
        let filepath = self
            .settings
            .hugo_post_dir()
            .join(format!("{safe_slug}.md"));
        let existed = filepath.exists();
        if existed {
            fs::remove_file(&filepath)
                .map_err(|e| format!("failed to remove {}: {e}", filepath.display()))?;
        }
        let signal = unique_signal();
        write_signal(&self.settings.build_signal_file, &signal)
            .map_err(|e| format!("signal write failed: {e}"))?;
        let (ok, detail) = self.wait_for_build(&signal, 60).await;
        if !ok {
            warn!("hugo rebuild after unpublish slug={safe_slug} did not finish cleanly: {detail}");
        }
        Ok(existed)
    }

    /// Removes multiple post markdown files under one lock and triggers a SINGLE Hugo rebuild.
    pub async fn unpublish_batch(&self, slugs: &[String]) -> Result<usize, String> {
        let _guard = self.lock.lock().await;
        let post_dir = self.settings.hugo_post_dir();
        let mut removed = 0usize;
        for slug in slugs {
            let safe_slug = sanitize_filename_slug(slug);
            if safe_slug.is_empty() {
                continue;
            }
            let filepath = post_dir.join(format!("{safe_slug}.md"));
            if filepath.exists() {
                fs::remove_file(&filepath)
                    .map_err(|e| format!("failed to remove {}: {e}", filepath.display()))?;
                removed += 1;
            }
        }
        if removed > 0 {
            let signal = unique_signal();
            write_signal(&self.settings.build_signal_file, &signal)
                .map_err(|e| format!("signal write failed: {e}"))?;
            let (ok, detail) = self.wait_for_build(&signal, 60).await;
            if !ok {
                warn!("hugo rebuild after batch unpublish ({removed} files) did not finish cleanly: {detail}");
            }
        }
        Ok(removed)
    }

    async fn wait_for_build(&self, expected_signal: &str, timeout_secs: u64) -> (bool, String) {
        let status_path = self.settings.build_status_file.clone();
        for _ in 0..timeout_secs {
            if let Ok(raw) = tokio::fs::read_to_string(&status_path).await {
                if let Ok(payload) = serde_json::from_str::<Value>(&raw) {
                    let status = payload
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_lowercase();
                    let signal = payload
                        .get("signal")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if signal == expected_signal {
                        if status == "ok" {
                            return (true, String::new());
                        }
                        if status == "error" {
                            let err = payload
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("hugo_build_failed");
                            return (false, err.to_string());
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        warn!("hugo build timeout expected_signal={expected_signal}");
        (false, "hugo_build_timeout".to_string())
    }
}

fn unique_signal() -> String {
    format!("{}-{}", utcnow_nanos(), Uuid::new_v4())
}

fn write_signal(path: &PathBuf, signal: &str) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("signal.tmp");
    fs::write(&tmp, signal.as_bytes())?;
    fs::rename(&tmp, path)
}

fn rollback_file(filepath: &PathBuf, prev_bytes: Option<Vec<u8>>) {
    match prev_bytes {
        Some(bytes) => {
            let _ = fs::write(filepath, bytes);
        }
        None => {
            let _ = fs::remove_file(filepath);
        }
    }
}

pub fn sanitize_filename_slug(slug: &str) -> String {
    let base = std::path::Path::new(slug)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    base.trim()
        .replace(['/', '\\', '\0'], "")
        .trim_matches('.')
        .to_string()
}

pub fn render_hugo_markdown(post: &Post) -> String {
    render_hugo_markdown_with_marginalia(post, &[])
}

pub fn render_hugo_markdown_with_marginalia(post: &Post, marginalia: &[PostMarginalia]) -> String {
    let mut front: serde_json::Map<String, Value> =
        match json_loads_or::<Value>(&post.front_matter, json!({})) {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
    front.insert("title".into(), json!(post.title));
    front.insert("slug".into(), json!(post.slug));
    front.insert("summary".into(), json!(post.summary));
    front.insert("description".into(), json!(post.summary));
    front.insert("draft".into(), json!(false));
    front
        .entry("date")
        .or_insert_with(|| json!(post.published_at.as_deref().unwrap_or(&post.created_at)));

    let mut lines = vec!["---".to_string()];
    for (k, v) in &front {
        lines.push(format!("{k}: {}", yaml_scalar(v)));
    }
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push(render_body(post));

    if !marginalia.is_empty() {
        lines.push(String::new());
        lines.push("---".to_string());
        for m in marginalia {
            let clean_note = m.note.trim().replace('\n', "\n> ");
            lines.push(String::new());
            lines.push(format!("> **纸背补记 · {}**", m.inscribed_date.trim()));
            lines.push(">".to_string());
            lines.push(format!("> {clean_note}"));
        }
    }

    format!("{}\n", lines.join("\n").trim())
}

fn render_body(post: &Post) -> String {
    let trimmed = post.content_markdown.trim_start();
    let mut lines = trimmed.lines();
    if let Some(first_line) = lines.next() {
        let fl = first_line.trim();
        if fl.starts_with('#') {
            let heading = normalize_title(fl, 64);
            if !heading.is_empty()
                && (heading == normalize_title(&post.title, 64) || is_generic_title(&heading, None))
            {
                return lines
                    .collect::<Vec<_>>()
                    .join("\n")
                    .trim_start()
                    .to_string();
            }
        }
    }
    post.content_markdown.clone()
}

/// FIX: Escape backslashes, newlines, and quotes in YAML scalars.
fn yaml_scalar(value: &Value) -> String {
    match value {
        Value::Array(arr) => {
            let inner = arr.iter().map(yaml_scalar).collect::<Vec<_>>().join(", ");
            format!("[{inner}]")
        }
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Null => "null".to_string(),
        Value::String(s) => {
            let esc = s
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
                .replace('\r', "\\r");
            format!("\"{esc}\"")
        }
        other => {
            let esc = other.to_string().replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{esc}\"")
        }
    }
}
