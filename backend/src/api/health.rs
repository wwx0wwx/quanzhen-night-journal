use crate::adapters::llm::USER_AGENT;
use crate::response::{success, success_status};
use crate::state::AppState;
use crate::utils::{parse_iso, utcnow};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use sysinfo::{Disks, Pid, System};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(health))
        .route("/ping", get(ping))
        .route("/ready", get(ready))
        .route("/system", get(system_health))
        .route("/metrics", get(metrics))
}

#[derive(Deserialize)]
struct HealthQuery {
    #[serde(default)]
    probe_external: bool,
}

async fn ping() -> Response {
    success(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Public readiness endpoint (no secrets): returns 200 ok or 503 degraded based on DB,
/// scheduler heartbeat, Hugo build status, and recent consecutive task failures.
async fn ready(State(state): State<AppState>) -> Response {
    let db_ok = state
        .pool
        .get()
        .ok()
        .and_then(|c| c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).ok())
        == Some(1);
    let sched = state.scheduler.status();
    let hb_fresh = parse_iso(&sched.last_heartbeat_at)
        .map(|dt| (utcnow() - dt).num_seconds() < 120)
        .unwrap_or(false);
    let build = state.publisher.read_build_status();
    let build_status = build
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let consec_failures = recent_consecutive_failures(&state);
    let ok = db_ok && sched.running && hb_fresh && build_status != "error" && consec_failures < 3;

    let body = json!({
        "status": if ok { "ok" } else { "degraded" },
        "db_ok": db_ok,
        "scheduler_ok": sched.running && hb_fresh,
        "hugo_build_status": build_status,
        "consecutive_failures": consec_failures,
    });
    if ok {
        success_status(StatusCode::OK, body)
    } else {
        success_status(StatusCode::SERVICE_UNAVAILABLE, body)
    }
}

async fn health(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let checks = collect_checks(&state, q.probe_external).await;
    success(json!({
        "status": severity_from_checks(&checks),
        "checks": checks,
    }))
}

async fn system_health(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HealthQuery>,
) -> Response {
    health(State(state), headers, Query(q)).await
}

async fn metrics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let mut sys = System::new();
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    let (rss, cpu) = sys
        .process(pid)
        .map(|p| (p.memory(), p.cpu_usage()))
        .unwrap_or((0, 0.0));

    let mut tasks_by_status = serde_json::Map::new();
    let mut posts_by_status = serde_json::Map::new();
    let mut memory_total = 0i64;
    if let Ok(conn) = state.pool.get() {
        if let Ok(mut stmt) =
            conn.prepare("SELECT status, COUNT(*) FROM generation_tasks GROUP BY status")
        {
            if let Ok(rows) =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            {
                for (st, cnt) in rows.flatten() {
                    tasks_by_status.insert(st, json!(cnt));
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT status, COUNT(*) FROM posts GROUP BY status") {
            if let Ok(rows) =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            {
                for (st, cnt) in rows.flatten() {
                    posts_by_status.insert(st, json!(cnt));
                }
            }
        }
        memory_total = conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .unwrap_or(0);
    }

    success(json!({
        "process": {
            "metrics": state.metrics.snapshot(),
            "rss_bytes": rss,
            "cpu_percent": cpu,
        },
        "tasks_by_status": tasks_by_status,
        "posts_by_status": posts_by_status,
        "memory_total": memory_total,
        "hugo_build": state.publisher.read_build_status(),
    }))
}

fn recent_consecutive_failures(state: &AppState) -> usize {
    let Ok(conn) = state.pool.get() else {
        return state.task_gate.consecutive_failures() as usize;
    };
    let mut stmt =
        match conn.prepare("SELECT status FROM generation_tasks ORDER BY id DESC LIMIT 20") {
            Ok(s) => s,
            Err(_) => return 0,
        };
    let mut count = 0usize;
    if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
        for st in rows.flatten() {
            if matches!(st.as_str(), "failed" | "circuit_open") {
                count += 1;
            } else if st == "published" {
                break;
            }
        }
    }
    count
}

fn severity_from_checks(checks: &Value) -> &'static str {
    let Some(map) = checks.as_object() else {
        return "ok";
    };
    let mut has_warn = false;
    for v in map.values() {
        match v.get("status").and_then(Value::as_str) {
            Some("error") => return "error",
            Some("warning") => has_warn = true,
            _ => {}
        }
    }
    if has_warn {
        "degraded"
    } else {
        "ok"
    }
}

async fn collect_checks(state: &AppState, probe_external: bool) -> Value {
    let db_check = match state.pool.get() {
        Ok(c) => {
            let ok = c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).ok() == Some(1);
            let enc: String = c
                .query_row("PRAGMA encoding", [], |r| r.get(0))
                .unwrap_or_else(|_| "unknown".to_string());
            let missing_vecs: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM posts p LEFT JOIN post_vectors v ON p.id = v.post_id WHERE p.status = 'published' AND v.post_id IS NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            json!({
                "status": if ok { "ok" } else { "error" },
                "encoding": enc,
                "missing_post_vectors": missing_vecs,
            })
        }
        Err(e) => json!({"status": "error", "detail": e.to_string()}),
    };

    let disks = Disks::new_with_refreshed_list();
    let disk_check = disks
        .iter()
        .find(|d| d.mount_point() == std::path::Path::new("/"))
        .or_else(|| disks.first())
        .map(|d| {
            let total = d.total_space();
            let free = d.available_space();
            let used = total.saturating_sub(free);
            let free_ratio = free as f64 / total.max(1) as f64;
            let st = if free_ratio >= 0.03 || free >= 2 * 1024 * 1024 * 1024 {
                "ok"
            } else {
                "warning"
            };
            json!({
                "status": st,
                "total_bytes": total,
                "used_bytes": used,
                "free_bytes": free,
                "free_ratio": (free_ratio * 10000.0).round() / 10000.0,
            })
        })
        .unwrap_or_else(|| json!({"status": "warning"}));

    let sched = state.scheduler.status();
    let llm_status = provider_status(state, "llm", probe_external).await;
    let emb_status = provider_status(state, "embedding", probe_external).await;
    let initialized = state.config.get_bool("system.initialized", false);
    let site_title_ready = !state
        .config
        .get("site.title", "")
        .unwrap_or_default()
        .is_empty();
    let domain_enabled = state.config.get_bool("site.domain_enabled", false);
    let domain_reason = state
        .config
        .get("site.domain_reason", "")
        .unwrap_or_default();
    let mut domain_check = json!({
        "status": "ok",
        "enabled": domain_enabled,
        "reason": domain_reason,
    });
    if probe_external && domain_enabled {
        let base_url = state.config.get("hugo.base_url", "/").unwrap_or_default();
        if base_url != "/" && !base_url.is_empty() {
            let reach = probe_http(&base_url).await;
            let is_err = reach.get("status").and_then(Value::as_str) == Some("error");
            if let Some(o) = domain_check.as_object_mut() {
                o.insert("blog_reachability".into(), reach);
                if is_err {
                    o.insert("status".into(), json!("error"));
                }
            }
        }
    }

    let consec = recent_consecutive_failures(state);
    let gen_check = json!({
        "status": if consec >= 3 { "error" } else if consec > 0 { "warning" } else { "ok" },
        "consecutive_failures": consec,
    });

    let backup_enabled = state.config.get_bool("backup.auto_enabled", false);
    let backup_ok = state.config.get_bool("backup.last_auto_ok", false);
    let backup_check = json!({
        "status": if !backup_enabled { "warning" } else if backup_ok { "ok" } else { "warning" },
        "auto_enabled": backup_enabled,
        "last_auto_ok": backup_ok,
        "last_auto_at": state.config.get("backup.last_auto_at", "").unwrap_or_default(),
    });

    let decrypt_errors = state.config.get_decrypt_error_keys();
    let enc_check = json!({
        "status": if decrypt_errors.is_empty() { "ok" } else { "error" },
        "key_source": state.encryptor.source(),
        "key_fingerprint": state.encryptor.key_fingerprint(),
        "decrypt_error_keys": decrypt_errors,
    });

    json!({
        "api": {"status": "ok"},
        "database": db_check,
        "disk": disk_check,
        "scheduler": {
            "status": if sched.running { "ok" } else { "warning" },
            "running": sched.running,
            "job_count": sched.job_count,
            "last_heartbeat_at": sched.last_heartbeat_at,
        },
        "folder_monitor": {
            "status": if state.folder_monitor.is_running() { "ok" } else { "warning" },
            "running": state.folder_monitor.is_running(),
        },
        "publisher": {
            "status": if state.publisher.health_check() { "ok" } else { "warning" },
            "target": "hugo",
        },
        "hugo_build": state.publisher.read_build_status(),
        "setup": {
            "status": if initialized { "ok" } else { "warning" },
            "initialized": initialized,
            "site_title_ready": site_title_ready,
        },
        "generation": gen_check,
        "backup": backup_check,
        "encryption": enc_check,
        "llm": llm_status,
        "embedding": emb_status,
        "domain": domain_check,
    })
}

async fn provider_status(state: &AppState, prefix: &str, probe_external: bool) -> Value {
    let base_url = state
        .config
        .get(&format!("{prefix}.base_url"), "")
        .unwrap_or_default();
    let model_id = state
        .config
        .get(&format!("{prefix}.model_id"), "")
        .unwrap_or_default();
    let api_key = state
        .config
        .get(&format!("{prefix}.api_key"), "")
        .unwrap_or_default();

    let mut missing = Vec::new();
    if base_url.is_empty() {
        missing.push("base_url");
    }
    if model_id.is_empty() {
        missing.push("model_id");
    }
    if api_key.is_empty() {
        missing.push("api_key");
    }

    let mut obj = serde_json::Map::new();
    obj.insert(
        "status".into(),
        json!(if missing.is_empty() { "ok" } else { "warning" }),
    );
    obj.insert("configured".into(), json!(missing.is_empty()));
    obj.insert("missing".into(), json!(missing));

    if missing.is_empty() && prefix == "embedding" {
        if let Some(hint) = state.embedding.config_hint(&base_url) {
            obj.insert("status".into(), json!("warning"));
            obj.insert("config_hint".into(), hint);
        }
    }

    if missing.is_empty() && probe_external {
        let reach = probe_provider(&base_url, &api_key).await;
        let rs = reach.get("status").and_then(Value::as_str).unwrap_or("");
        if matches!(rs, "error" | "warning") {
            obj.insert("status".into(), json!("warning"));
        }
        obj.insert("reachability".into(), reach);
    } else {
        obj.insert(
            "reachability".into(),
            json!({"status": if !probe_external { "skipped" } else { "not_configured" }}),
        );
    }
    Value::Object(obj)
}

async fn probe_http(url: &str) -> Value {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap_or_default();
    match client.get(url).send().await {
        Ok(resp) => {
            let s = resp.status().as_u16();
            if (200..400).contains(&s) {
                json!({"status": "ok", "http_status": s})
            } else if s == 429 {
                json!({"status": "warning", "http_status": s, "detail": "rate_limited"})
            } else {
                json!({"status": "error", "http_status": s})
            }
        }
        Err(e) => json!({"status": "error", "detail": e.to_string()}),
    }
}

async fn probe_provider(base_url: &str, api_key: &str) -> Value {
    let url = format!("{}/models", base_url.trim().trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap_or_default();
    match client.get(&url).bearer_auth(api_key).send().await {
        Ok(resp) => {
            let s = resp.status().as_u16();
            if (200..300).contains(&s) {
                json!({"status": "ok", "http_status": s, "endpoint": "/models"})
            } else if s == 429 {
                json!({"status": "warning", "http_status": s, "endpoint": "/models", "detail": "rate_limited"})
            } else {
                let detail = match s {
                    401 => "auth_failed",
                    403 => "auth_forbidden",
                    404 => "models_endpoint_not_found",
                    _ => "provider_probe_failed",
                };
                json!({"status": "error", "http_status": s, "endpoint": "/models", "detail": detail})
            }
        }
        Err(e) => json!({"status": "error", "endpoint": "/models", "detail": e.to_string()}),
    }
}
