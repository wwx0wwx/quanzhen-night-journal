use crate::config::Settings;
use crate::db::DbPool;
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha1::{Digest as _, Sha1};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub fn utcnow() -> DateTime<Utc> {
    Utc::now()
}

pub fn utcnow_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn utcnow_nanos() -> i128 {
    Utc::now()
        .timestamp_nanos_opt()
        .map(i128::from)
        .unwrap_or_else(|| Utc::now().timestamp_micros() as i128 * 1000)
}

pub fn parse_iso(value: &str) -> Option<DateTime<Utc>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    let normalized = trimmed.replace(' ', "T");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&format!("{normalized}Z")) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return Some(DateTime::from_naive_utc_and_offset(naive, Utc));
    }
    None
}

pub fn json_loads_or<T: serde::de::DeserializeOwned>(raw: &str, default: T) -> T {
    if raw.trim().is_empty() {
        return default;
    }
    serde_json::from_str(raw).unwrap_or(default)
}

pub fn json_dumps<T: serde::Serialize + ?Sized>(val: &T) -> String {
    serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string())
}

// ── Text Integrity & Sanitization ────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct TextIntegrityIssue {
    pub code: &'static str,
    pub detail: &'static str,
}

fn is_cjk(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}

pub fn inspect_text_integrity(value: &str) -> Vec<TextIntegrityIssue> {
    let text = value.replace('\u{feff}', "");
    let visible: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if visible.is_empty() {
        return vec![];
    }
    let mut issues = Vec::new();
    if text.contains('\u{fffd}') {
        issues.push(TextIntegrityIssue {
            code: "replacement_character_detected",
            detail: "contains U+FFFD replacement character",
        });
    }
    let placeholder_count = visible.iter().filter(|&&c| c == '?').count();
    let readable_count = visible
        .iter()
        .filter(|&&c| c.is_alphanumeric() || is_cjk(c))
        .count();
    let ratio = placeholder_count as f64 / visible.len().max(1) as f64;
    if placeholder_count >= 2 && ratio >= 0.35 && readable_count <= placeholder_count {
        issues.push(TextIntegrityIssue {
            code: "placeholder_question_marks_detected",
            detail: "contains too many placeholder question marks",
        });
    }
    issues
}

pub fn ensure_text_integrity(value: &str, field_name: &str) -> Result<String, String> {
    let issues = inspect_text_integrity(value);
    if let Some(first) = issues.first() {
        return Err(format!("{field_name}:{}", first.code));
    }
    Ok(value.to_string())
}

pub fn sanitize_plain_text(value: &str, max_length: usize) -> String {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    static SPACE_RE: OnceLock<Regex> = OnceLock::new();
    let tag_re = TAG_RE.get_or_init(|| Regex::new(r"</?[A-Za-z][^>]*>").unwrap());
    let space_re = SPACE_RE.get_or_init(|| Regex::new(r"\s+").unwrap());

    let mut text = value.replace(['\0', '\u{feff}'], "");
    text = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let stripped = tag_re.replace_all(&text, "");
    let collapsed = space_re.replace_all(&stripped, " ").trim().to_string();
    if max_length > 0 {
        collapsed
            .chars()
            .take(max_length)
            .collect::<String>()
            .trim()
            .to_string()
    } else {
        collapsed
    }
}

// ── Title & Summary Processing ───────────────────────────────────────────────

const GENERIC_TITLES: &[&str] = &[
    "夜记",
    "未命名夜记",
    "无题",
    "untitled",
    "night note",
    "night journal",
    "journal",
    "article",
];

pub fn normalize_title(value: &str, max_length: usize) -> String {
    static HEADING_RE: OnceLock<Regex> = OnceLock::new();
    static LEADING_NOISE_RE: OnceLock<Regex> = OnceLock::new();
    static TRAILING_NOISE_RE: OnceLock<Regex> = OnceLock::new();
    static SPACE_RE: OnceLock<Regex> = OnceLock::new();
    let heading_re = HEADING_RE.get_or_init(|| Regex::new(r"^\s{0,3}#{1,6}\s*").unwrap());
    let leading_re = LEADING_NOISE_RE
        .get_or_init(|| Regex::new(r"^[\s\u{3000}>*`~=_\-+:：;；,，.!！?？、·]+").unwrap());
    let trailing_re = TRAILING_NOISE_RE
        .get_or_init(|| Regex::new(r"[\s\u{3000}>*`~=_\-+:：;；,，.!！?？、·]+$").unwrap());
    let space_re = SPACE_RE.get_or_init(|| Regex::new(r"\s+").unwrap());

    let t = value.replace('\u{feff}', "");
    let t = t.trim();
    let t = heading_re.replace(t, "");
    let mut t = leading_re.replace(&t, "").to_string();
    t = trailing_re.replace(&t, "").to_string();
    // Strip wrapping Chinese book title marks 《...》 produced intermittently by models.
    let trimmed = t.trim();
    if trimmed.starts_with('《') && trimmed.ends_with('》') && trimmed.chars().count() >= 3 {
        let mut chars = trimmed.chars();
        chars.next();
        chars.next_back();
        t = chars.as_str().trim().to_string();
    }
    let t = space_re.replace_all(&t, " ").trim().to_string();
    if max_length > 0 {
        t.chars()
            .take(max_length)
            .collect::<String>()
            .trim()
            .to_string()
    } else {
        t
    }
}

pub fn is_generic_title(title: &str, site_title: Option<&str>) -> bool {
    let normalized = normalize_title(title, 64);
    if normalized.is_empty() {
        return true;
    }
    if let Some(st) = site_title {
        if !st.trim().is_empty() && normalized == normalize_title(st, 64) {
            return true;
        }
    }
    let lower = normalized.to_lowercase();
    GENERIC_TITLES.iter().any(|g| g.to_lowercase() == lower)
}

pub fn extract_title(
    content: &str,
    fallback: &str,
    max_length: usize,
    invalid_titles: &[String],
) -> String {
    static HEADING_RE: OnceLock<Regex> = OnceLock::new();
    static TITLE_BREAK_RE: OnceLock<Regex> = OnceLock::new();
    let heading_re = HEADING_RE.get_or_init(|| Regex::new(r"^\s{0,3}#{1,6}\s*").unwrap());
    let break_re = TITLE_BREAK_RE.get_or_init(|| Regex::new(r"[。！？!?，,；;：:]").unwrap());

    let invalid: Vec<String> = invalid_titles
        .iter()
        .map(|s| normalize_title(s, max_length))
        .filter(|s| !s.is_empty())
        .collect();

    for line in content.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if heading_re.is_match(line) {
            let candidate = normalize_title(line, max_length);
            if !candidate.is_empty() && !invalid.contains(&candidate) {
                return candidate;
            }
        }
    }

    for line in content.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        let candidate = normalize_title(line, max_length * 2);
        let norm_short = normalize_title(&candidate, max_length);
        if candidate.is_empty() || invalid.contains(&norm_short) {
            continue;
        }
        let segment = break_re
            .split(&candidate)
            .next()
            .unwrap_or(&candidate)
            .trim();
        let cleaned = normalize_title(
            if segment.is_empty() {
                &candidate
            } else {
                segment
            },
            max_length,
        );
        if !cleaned.is_empty() && !invalid.contains(&cleaned) {
            return cleaned;
        }
    }

    fallback.to_string()
}

pub fn derive_summary(content: &str, title: Option<&str>, max_length: usize) -> String {
    static HEADING_RE: OnceLock<Regex> = OnceLock::new();
    static SPACE_RE: OnceLock<Regex> = OnceLock::new();
    static SENT_RE: OnceLock<Regex> = OnceLock::new();
    let heading_re = HEADING_RE.get_or_init(|| Regex::new(r"^\s{0,3}#{1,6}\s*").unwrap());
    let space_re = SPACE_RE.get_or_init(|| Regex::new(r"\s+").unwrap());
    let sent_re = SENT_RE.get_or_init(|| Regex::new(r"[。！？!?]+").unwrap());

    let norm_title = title
        .map(|t| normalize_title(t, max_length))
        .unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    let mut heading_skipped = false;

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        if heading_re.is_match(line) {
            heading_skipped = true;
            continue;
        }
        lines.push(line.to_string());
    }

    if !norm_title.is_empty() && !lines.is_empty() {
        let first = space_re.replace_all(&lines[0], " ").trim().to_string();
        if let Some(rest) = first.strip_prefix(&norm_title) {
            let trimmed_rest = rest
                .trim_start_matches([
                    '：', ':', '-', '—', ' ', '，', ',', '。', '.', '!', '！', '?', '？', '；', ';',
                ])
                .to_string();
            if lines.len() > 1 {
                lines.remove(0);
            } else if !trimmed_rest.is_empty() {
                lines = vec![trimmed_rest];
            } else {
                lines.clear();
            }
        }
    }

    let mut source = if lines.is_empty() {
        if heading_skipped {
            norm_title.clone()
        } else {
            String::new()
        }
    } else {
        lines.join(" ")
    };

    source = space_re.replace_all(&source, " ").trim().to_string();
    if !norm_title.is_empty() {
        if let Some(rest) = source.strip_prefix(&norm_title) {
            source = rest
                .trim_start_matches(['：', ':', '-', '—', ' '])
                .to_string();
        }
    }

    // Cap to 2 sentences.
    let mut end_idx = source.len();
    let mut count = 0;
    for m in sent_re.find_iter(&source) {
        count += 1;
        if count == 2 {
            end_idx = m.end();
            break;
        }
    }
    let capped = source[..end_idx].trim();
    let out = if max_length > 0 {
        capped
            .chars()
            .take(max_length)
            .collect::<String>()
            .trim()
            .to_string()
    } else {
        capped.to_string()
    };
    if out.is_empty() {
        norm_title
    } else {
        out
    }
}

// ── Slugify ──────────────────────────────────────────────────────────────────

pub fn slugify(value: &str, fallback_prefix: &str, max_length: usize) -> String {
    static DASH_RE: OnceLock<Regex> = OnceLock::new();
    let dash_re = DASH_RE.get_or_init(|| Regex::new(r"-{2,}").unwrap());

    let normalized: String = value.nfkc().collect();
    let mut parts = String::new();
    let mut last_dash = false;

    for ch in normalized.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            parts.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                parts.push(lc);
            }
            last_dash = false;
        } else if !parts.is_empty() && !last_dash {
            parts.push('-');
            last_dash = true;
        }
    }

    let mut slug = dash_re
        .replace_all(&parts, "-")
        .trim_matches('-')
        .to_string();
    if max_length > 0 && slug.chars().count() > max_length {
        slug = slug
            .chars()
            .take(max_length)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string();
    }
    if !slug.is_empty() {
        return slug;
    }

    let prefix: String = fallback_prefix
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let prefix = dash_re
        .replace_all(&prefix, "-")
        .trim_matches('-')
        .to_string();
    let prefix = if prefix.is_empty() { "note" } else { &prefix };
    let mut hasher = Sha1::new();
    let seed = if normalized.trim().is_empty() {
        "empty"
    } else {
        normalized.trim()
    };
    hasher.update(seed.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{prefix}-{}", &digest[..8])
}

pub fn is_placeholder_slug(value: &str) -> bool {
    static PLACEHOLDER_RE: OnceLock<Regex> = OnceLock::new();
    let re =
        PLACEHOLDER_RE.get_or_init(|| Regex::new(r"(?i)^(?:\d+-)?untitled(?:-\d+)?$").unwrap());
    let slug = value.trim().trim_matches('-');
    slug.is_empty() || re.is_match(slug)
}

// ── Tokenization & Overlap ───────────────────────────────────────────────────

pub fn tokenize_for_search(text: &str, max_tokens: usize) -> Vec<String> {
    static ASCII_RE: OnceLock<Regex> = OnceLock::new();
    let ascii_re = ASCII_RE.get_or_init(|| Regex::new(r"(?i)[a-z0-9_]{2,}").unwrap());
    let normalized = text.trim().to_lowercase();
    if normalized.is_empty() {
        return vec![];
    }
    let mut tokens = Vec::new();
    let mut seen = std::collections::HashSet::new();
    fn push_tok(tokens: &mut Vec<String>, seen: &mut std::collections::HashSet<String>, tok: &str) {
        let t = tok.trim();
        if !t.is_empty() && seen.insert(t.to_string()) {
            tokens.push(t.to_string());
        }
    }
    for m in ascii_re.find_iter(&normalized) {
        push_tok(&mut tokens, &mut seen, m.as_str());
        if tokens.len() >= max_tokens {
            return tokens;
        }
    }
    let cjk_only = ascii_re.replace_all(&normalized, " ");
    let cjk_chars: Vec<char> = cjk_only.chars().filter(|&c| is_cjk(c)).collect();
    for &c in &cjk_chars {
        let s = c.to_string();
        push_tok(&mut tokens, &mut seen, &s);
        if tokens.len() >= max_tokens {
            return tokens;
        }
    }
    for win in cjk_chars.windows(2) {
        let mut bi = String::new();
        bi.push(win[0]);
        bi.push(win[1]);
        push_tok(&mut tokens, &mut seen, &bi);
        if tokens.len() >= max_tokens {
            return tokens;
        }
    }
    for part in normalized.split_whitespace() {
        push_tok(&mut tokens, &mut seen, part);
        if tokens.len() >= max_tokens {
            break;
        }
    }
    tokens
}

pub fn token_overlap_score(query: &str, document: &str) -> f64 {
    let q_toks: std::collections::HashSet<String> =
        tokenize_for_search(query, 64).into_iter().collect();
    if q_toks.is_empty() {
        return 0.0;
    }
    let d_toks: std::collections::HashSet<String> =
        tokenize_for_search(document, 256).into_iter().collect();
    if d_toks.is_empty() {
        return 0.0;
    }
    let overlap = q_toks.intersection(&d_toks).count();
    if overlap == 0 {
        let doc_lower = document.to_lowercase();
        let hits = q_toks
            .iter()
            .filter(|t| doc_lower.contains(t.as_str()))
            .count();
        if hits == 0 {
            return 0.0;
        }
        return hits as f64 / q_toks.len().max(1) as f64;
    }
    let union = q_toks.union(&d_toks).count();
    overlap as f64 / union.max(1) as f64
}

pub fn estimate_tokens(text: &str) -> i64 {
    if text.is_empty() {
        return 0;
    }
    let mut cjk = 0usize;
    let mut other = 0usize;
    for c in text.chars() {
        if is_cjk(c) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    // CJK chars average ~1.1-1.3 tokens on modern tokenizers; ASCII ~4 chars/token.
    ((cjk as f64 * 1.2) + (other as f64 / 4.0)).ceil().max(1.0) as i64
}

// ── Audit Logging & Catalog ──────────────────────────────────────────────────

pub const KNOWN_AUDIT_EVENTS: &[(&str, &str, &str)] = &[
    ("auth.login", "管理员登录", "管理员账号"),
    ("auth.login_fail", "登录失败", "管理员账号"),
    ("auth.logout", "退出登录", "管理员账号"),
    ("auth.change_password", "修改密码", "管理员账号"),
    ("auth.2fa.required", "触发双因素验证", "管理员账号"),
    ("auth.2fa.login_ok", "双因素登录成功", "管理员账号"),
    ("auth.2fa.login_fail", "双因素登录失败", "管理员账号"),
    ("auth.2fa.setup", "发起双因素绑定", "管理员账号"),
    ("auth.2fa.confirm", "确认双因素绑定", "管理员账号"),
    ("auth.2fa.confirm_fail", "确认双因素失败", "管理员账号"),
    ("auth.2fa.disable", "停用双因素验证", "管理员账号"),
    ("setup.complete", "完成首次配置", "首次配置"),
    ("config.update", "更新系统设置", "系统设置"),
    ("config.reveal_secret", "查看敏感配置", "系统设置"),
    ("persona.create", "创建人格设定", "人格设定"),
    ("persona.update", "修改人格设定", "人格设定"),
    ("persona.delete", "删除人格设定", "人格设定"),
    ("persona.activate", "启用人格设定", "人格设定"),
    ("persona.repair_corrupted", "修复人格设定", "人格设定"),
    ("memory.create", "创建记忆碎片", "记忆碎片"),
    ("memory.update", "修改记忆碎片", "记忆碎片"),
    ("memory.delete", "删除记忆碎片", "记忆碎片"),
    ("memory.promote", "提升记忆等级", "记忆碎片"),
    ("post.create", "创建文章", "文章"),
    ("post.update", "修改文章", "文章"),
    ("post.delete", "删除文章", "文章"),
    ("post.publish", "发布文章", "文章"),
    ("post.approve", "审核通过", "文章"),
    ("post.archive", "归档文章", "文章"),
    ("post.revert", "回退文章版本", "文章"),
    ("task.create", "创建写作任务", "写作任务"),
    ("task.status_change", "任务状态变更", "写作任务"),
    ("ghost.export", "导出备份", "备份包"),
    ("ghost.import", "导入备份", "备份包"),
    ("ghost.delete_export", "删除备份包", "备份包"),
    ("ghost.download_export", "下载备份包", "备份包"),
    ("ghost.prune_exports", "清理旧备份包", "备份包"),
    ("ghost.backup_database", "备份数据库", "数据库快照"),
    (
        "ghost.download_database_backup",
        "下载数据库快照",
        "数据库快照",
    ),
    (
        "ghost.delete_database_backup",
        "删除数据库快照",
        "数据库快照",
    ),
    (
        "ghost.prune_database_backups",
        "清理旧数据库快照",
        "数据库快照",
    ),
    ("backup.auto", "自动备份成功", "数据库快照"),
    ("backup.auto_failed", "自动备份失败", "数据库快照"),
    ("notify.delivery_failed", "告警推送失败", "告警通知"),
    ("folder_monitor.create", "新增监听目录", "监听目录"),
    ("folder_monitor.delete", "删除监听目录", "监听目录"),
    ("system.ensure_encryption_key", "补齐系统保护项", "启动自检"),
    ("system.ensure_seed_persona", "补齐默认人格设定", "启动自检"),
    ("system.import_legacy_assets", "导入旧数据", "启动自检"),
    ("system.apply_site_runtime", "刷新站点访问设置", "启动自检"),
    ("system.restart_recovery", "恢复中断任务", "启动自检"),
    (
        "system.consecutive_failure_alert",
        "连续失败告警",
        "系统健康",
    ),
    ("system.signoff_reminder", "人工签发超时提醒", "写作任务"),
    ("world.probe_sync", "暗桩巡检", "世界引擎"),
    ("world.inject_stone", "投石入水", "世界引擎"),
    ("world.retract_stone", "撤回投石", "世界引擎"),
    ("world.update_inventory", "更新随身物匣", "世界引擎"),
    ("world.update_thread", "更新伏笔线", "世界引擎"),
    ("world.inscribe_marginalia", "手动落笔纸背补记", "世界引擎"),
    ("world.update_fact", "更新待印证旧断", "世界引擎"),
    ("world.set_rest_days", "调整剧情休笔", "世界引擎"),
    ("narrative.story_rest", "剧情休笔跳过槽位", "定时任务"),
    ("post.batch", "批量管理文章", "文章"),
];

pub fn ensure_audit_event_definitions(pool: &DbPool) -> Result<()> {
    let conn = pool.get()?;
    let now = utcnow_iso();
    for (action, display_name, target_label) in KNOWN_AUDIT_EVENTS {
        let existing: Option<(String, Option<String>)> = conn
            .query_row(
                "SELECT display_name, target_label FROM audit_event_definitions WHERE action = ?1",
                params![action],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match existing {
            None => {
                conn.execute(
                    "INSERT INTO audit_event_definitions (action, display_name, target_label, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?4)",
                    params![action, display_name, target_label, now],
                )?;
            }
            Some((dn, tl)) if dn != *display_name || tl.as_deref() != Some(*target_label) => {
                conn.execute(
                    "UPDATE audit_event_definitions SET display_name = ?2, target_label = ?3, updated_at = ?4 WHERE action = ?1",
                    params![action, display_name, target_label, now],
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn log_audit(
    conn: &rusqlite::Connection,
    actor: &str,
    action: &str,
    target_type: Option<&str>,
    target_id: Option<&str>,
    detail: Option<Value>,
    ip_address: Option<&str>,
    severity: &str,
) {
    let valid_actor = match actor {
        "system" | "user" | "scheduler" | "webhook" => actor,
        _ => "system",
    };
    let valid_sev = match severity {
        "info" | "warning" | "critical" => severity,
        _ => "info",
    };
    let detail_str = json_dumps(&detail.unwrap_or_else(|| json!({})));
    let _ = conn.execute(
        "INSERT INTO audit_logs (timestamp, actor, action, target_type, target_id, detail, ip_address, severity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            utcnow_iso(),
            valid_actor,
            action,
            target_type,
            target_id,
            detail_str,
            ip_address,
            valid_sev
        ],
    );
}

// ── Preset Loading & Seed Posts ──────────────────────────────────────────────

pub fn load_preset_persona(settings: &Settings, preset_name: Option<&str>) -> Value {
    let name = preset_name.unwrap_or(&settings.default_preset);
    let path = settings.presets_dir.join(name).join("persona.json");
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            return v;
        }
    }
    json!({ "name": name })
}

pub fn load_preset_memories(settings: &Settings, preset_name: Option<&str>) -> Vec<Value> {
    let name = preset_name.unwrap_or(&settings.default_preset);
    let path = settings.presets_dir.join(name).join("memories.json");
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<Vec<Value>>(&raw) {
            return v;
        }
    }
    vec![]
}

pub fn preset_posts_dir(settings: &Settings, preset_name: Option<&str>) -> Option<PathBuf> {
    let name = preset_name.unwrap_or(&settings.default_preset);
    let dir = settings.presets_dir.join(name).join("posts");
    if dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&dir) {
            if entries
                .filter_map(|e| e.ok())
                .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("md"))
            {
                return Some(dir);
            }
        }
    }
    None
}

pub fn parse_frontmatter(raw: &str) -> (Value, String) {
    if let Some(after_open) = raw.strip_prefix("---") {
        if let Some(idx) = after_open.find("\n---") {
            let fm_str = &after_open[..idx];
            let body = after_open[idx + 4..].trim().to_string();
            let mut map = serde_json::Map::new();
            for line in fm_str.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim().to_string();
                    let val_raw = v.trim();
                    let unquoted = val_raw.trim_matches('"');
                    if unquoted.starts_with('[') && unquoted.ends_with(']') {
                        if let Ok(arr) = serde_json::from_str::<Value>(unquoted) {
                            map.insert(key, arr);
                            continue;
                        }
                    }
                    map.insert(key, Value::String(unquoted.to_string()));
                }
            }
            return (Value::Object(map), body);
        }
    }
    (json!({}), raw.trim().to_string())
}

pub fn create_seed_posts(
    pool: &DbPool,
    settings: &Settings,
    persona_id: Option<i64>,
) -> Result<usize> {
    let Some(dir) = preset_posts_dir(settings, None) else {
        return Ok(0);
    };
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("md"))
        .collect();
    files.sort();

    let conn = pool.get()?;
    let mut imported = 0usize;
    let hugo_posts = settings.hugo_post_dir();
    fs::create_dir_all(&hugo_posts)?;

    for md_file in files {
        let slug = md_file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("seed")
            .to_string();
        let exists: Option<i64> = conn
            .query_row("SELECT id FROM posts WHERE slug = ?1", params![slug], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_some() {
            continue;
        }
        let raw = fs::read_to_string(&md_file)?;
        let (front, body) = parse_frontmatter(&raw);
        let title = front
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(&slug)
            .to_string();
        let summary = front
            .get("description")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| body.chars().take(120).collect());
        let date = front
            .get("date")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(utcnow_iso);
        let now = utcnow_iso();
        conn.execute(
            "INSERT INTO posts (title, slug, front_matter, content_markdown, summary, status, persona_id, task_id, published_at, revision, publish_target, digital_stamp, review_info, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'published', ?6, NULL, ?7, 1, 'hugo', NULL, '{}', ?7, ?8)",
            params![title, slug, json_dumps(&front), body, summary, persona_id, date, now],
        )?;
        let dest = hugo_posts.join(md_file.file_name().unwrap());
        if !dest.exists() {
            let _ = fs::copy(&md_file, &dest);
        }
        imported += 1;
    }
    Ok(imported)
}

pub fn normalize_cron_expr(expr: &str) -> String {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() == 5 {
        // Convert Unix day-of-week numbers (0/7=SUN, 1=MON .. 6=SAT) to unambiguous names for `cron` 0.13.
        let dow = match parts[4] {
            "0" | "7" => "SUN",
            "1" => "MON",
            "2" => "TUE",
            "3" => "WED",
            "4" => "THU",
            "5" => "FRI",
            "6" => "SAT",
            other => other,
        };
        format!(
            "0 {} {} {} {} {}",
            parts[0], parts[1], parts[2], parts[3], dow
        )
    } else {
        expr.trim().to_string()
    }
}
