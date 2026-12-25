use crate::adapters::llm::USER_AGENT;
use crate::models::{post_to_dict, row_to_post, row_to_task, task_to_dict, GenerationTask, Post};
use crate::response::{error, success};
use crate::security::ssrf::validate_outbound_url;
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(dashboard))
        .route("/probe-blog", post(probe_blog))
}

async fn dashboard(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };

    let posts: Vec<Post> = conn
        .prepare("SELECT * FROM posts ORDER BY created_at DESC LIMIT 5")
        .ok()
        .and_then(|mut s| {
            s.query_map([], row_to_post)
                .ok()
                .map(|it| it.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();
    let tasks: Vec<GenerationTask> = conn
        .prepare("SELECT * FROM generation_tasks ORDER BY started_at DESC LIMIT 8")
        .ok()
        .and_then(|mut s| {
            s.query_map([], row_to_task)
                .ok()
                .map(|it| it.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();

    // FIX: Aggregate ALL unresolved risk counts across the whole table (not just last 8 tasks!),
    // so long-stuck waiting_human_signoff tasks (like #112) NEVER disappear from Dashboard!
    let failed_total: i64 = conn
        .query_row("SELECT COUNT(*) FROM generation_tasks WHERE status = 'failed' AND acknowledged_at IS NULL", [], |r| r.get(0))
        .unwrap_or(0);
    let failed_ack: i64 = conn
        .query_row("SELECT COUNT(*) FROM generation_tasks WHERE status = 'failed' AND acknowledged_at IS NOT NULL", [], |r| r.get(0))
        .unwrap_or(0);
    let circuit_total: i64 = conn
        .query_row("SELECT COUNT(*) FROM generation_tasks WHERE status = 'circuit_open' AND acknowledged_at IS NULL", [], |r| r.get(0))
        .unwrap_or(0);
    let circuit_ack: i64 = conn
        .query_row("SELECT COUNT(*) FROM generation_tasks WHERE status = 'circuit_open' AND acknowledged_at IS NOT NULL", [], |r| r.get(0))
        .unwrap_or(0);
    let waiting_signoff: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM generation_tasks WHERE status = 'waiting_human_signoff'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    let unresolved_tasks: Vec<GenerationTask> = conn
        .prepare(
            "SELECT * FROM generation_tasks
             WHERE status = 'waiting_human_signoff'
                OR (status IN ('failed', 'circuit_open') AND acknowledged_at IS NULL)
             ORDER BY CASE WHEN status = 'waiting_human_signoff' THEN 0 ELSE 1 END, id DESC
             LIMIT 10",
        )
        .ok()
        .and_then(|mut s| {
            s.query_map([], row_to_task)
                .ok()
                .map(|it| it.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();

    let today_date = chrono::Utc::now().date_naive();
    let today_prefix = format!("{}%", today_date.format("%Y-%m-%d"));
    let today_pv: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM public_page_views WHERE created_at LIKE ?1",
            params![today_prefix],
            |r| r.get(0),
        )
        .unwrap_or(0);

    // 30-day contiguous publishing activity heatmap (date -> posts, chars).
    let start_date = today_date - chrono::Duration::days(29);
    let start_str = start_date.format("%Y-%m-%d").to_string();
    let mut act_map: HashMap<String, (i64, i64)> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT substr(COALESCE(published_at, created_at), 1, 10) AS d, COUNT(*), COALESCE(SUM(LENGTH(content_markdown)), 0)
         FROM posts
         WHERE status = 'published' AND substr(COALESCE(published_at, created_at), 1, 10) >= ?1
         GROUP BY d",
    ) {
        if let Ok(rows) = stmt.query_map(params![start_str], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        }) {
            for (d, cnt, chars) in rows.flatten() {
                act_map.insert(d, (cnt, chars));
            }
        }
    }
    let activity_30d: Vec<Value> = (0..30)
        .map(|offset| {
            let d = (start_date + chrono::Duration::days(offset))
                .format("%Y-%m-%d")
                .to_string();
            let (posts_n, chars_n) = act_map.get(&d).copied().unwrap_or((0, 0));
            json!({"date": d, "posts": posts_n, "chars": chars_n})
        })
        .collect();

    let mut post_map: HashMap<i64, Post> = posts.iter().map(|p| (p.id, p.clone())).collect();
    for t in &tasks {
        if let Some(pid) = t.post_id {
            if let std::collections::hash_map::Entry::Vacant(e) = post_map.entry(pid) {
                if let Ok(p) = conn.query_row(
                    "SELECT * FROM posts WHERE id = ?1",
                    params![pid],
                    row_to_post,
                ) {
                    e.insert(p);
                }
            }
        }
    }
    let mut task_map: HashMap<i64, GenerationTask> =
        tasks.iter().map(|t| (t.id, t.clone())).collect();
    for p in &posts {
        if let Some(tid) = p.task_id {
            if let std::collections::hash_map::Entry::Vacant(e) = task_map.entry(tid) {
                if let Ok(t) = conn.query_row(
                    "SELECT * FROM generation_tasks WHERE id = ?1",
                    params![tid],
                    row_to_task,
                ) {
                    e.insert(t);
                }
            }
        }
    }
    drop(conn);

    // Local cached coherence score — ZERO external embedding calls on dashboard load!
    let (persona_score, memory_score) = if let Some(pid) = posts.first().and_then(|p| p.persona_id)
    {
        (
            state.persona_engine.calculate_stability_score(pid),
            state.memory.calculate_coherence_score(pid),
        )
    } else {
        (80.0, 80.0)
    };

    let recent_tasks: Vec<Value> = tasks
        .iter()
        .map(|t| task_to_dict(t, t.post_id.and_then(|id| post_map.get(&id))))
        .collect();

    let attention_items: Vec<Value> = unresolved_tasks
        .iter()
        .take(5)
        .map(|t| {
            if t.status == "waiting_human_signoff" {
                json!({
                    "severity": "warning",
                    "task_id": t.id,
                    "label": "waiting_human_signoff",
                    "message": "高风险稿件等待人工签发",
                })
            } else {
                json!({
                    "severity": "error",
                    "task_id": t.id,
                    "label": t.error_code.as_deref().unwrap_or(&t.status),
                    "message": t.error_message.as_deref().unwrap_or("任务执行失败"),
                })
            }
        })
        .collect();

    let llm_ready = !state
        .config
        .get("llm.base_url", "")
        .unwrap_or_default()
        .is_empty()
        && !state
            .config
            .get("llm.model_id", "")
            .unwrap_or_default()
            .is_empty();
    let emb_ready = !state
        .config
        .get("embedding.base_url", "")
        .unwrap_or_default()
        .is_empty()
        && !state
            .config
            .get("embedding.model_id", "")
            .unwrap_or_default()
            .is_empty();
    let sys_init = state.config.get_bool("system.initialized", false);
    let domain_enabled = state.config.get_bool("site.domain_enabled", false);
    let is_hibernating = state
        .cost
        .check_budget()
        .map(|b| b.is_hibernating)
        .unwrap_or(false);

    success(json!({
        "recent_posts": posts.iter().map(|p| post_to_dict(p, p.task_id.and_then(|id| task_map.get(&id)))).collect::<Vec<_>>(),
        "recent_tasks": recent_tasks,
        "cost": state.cost.get_summary("daily").unwrap_or_else(|_| json!({"period": "daily", "cost": 0, "tokens": 0})),
        "is_hibernating": is_hibernating,
        "activity_30d": activity_30d,
        "persona_stability": persona_score,
        "memory_coherence": memory_score,
        "risk_overview": {
            "failed": failed_total,
            "circuit_open": circuit_total,
            "waiting_human_signoff": waiting_signoff,
            "failed_acknowledged": failed_ack,
            "circuit_open_acknowledged": circuit_ack,
        },
        "attention_items": attention_items,
        "domain_status": {
            "domain": state.config.get("site.domain", "").unwrap_or_default(),
            "enabled": domain_enabled,
            "status": state.config.get("site.domain_status", "disabled").unwrap_or_default(),
            "reason": state.config.get("site.domain_reason", "").unwrap_or_default(),
            "checked_at": state.config.get("site.domain_checked_at", "").unwrap_or_default(),
            "base_url": state.config.get("hugo.base_url", "/").unwrap_or_default(),
        },
        "click_stats": {
            "today_page_views": today_pv,
        },
        "config_status": {
            "system_initialized": sys_init,
            "llm_ready": llm_ready,
            "embedding_ready": emb_ready,
            "domain_enabled": domain_enabled,
        },
    }))
}

async fn probe_blog(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if !state.config.get_bool("site.domain_enabled", false) {
        return success(json!({"reachable": false, "reason": "域名未启用，无法探测公网可达性。"}));
    }
    let base_url = state.config.get("hugo.base_url", "/").unwrap_or_default();
    if base_url.trim().is_empty() || base_url == "/" {
        return success(json!({"reachable": false, "reason": "未配置公开地址，无法探测。"}));
    }
    if let Err(err) =
        validate_outbound_url(&base_url, state.settings.allow_private_upstream_urls).await
    {
        return success(json!({"reachable": false, "reason": format!("目标地址被拒绝：{err}")}));
    }
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(6))
        .build()
        .unwrap_or_default();
    match client.get(&base_url).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            if status < 500 {
                success(json!({
                    "reachable": true,
                    "http_status": status,
                    "reason": format!("博客公网可达（HTTP {status}）。"),
                }))
            } else {
                success(json!({
                    "reachable": false,
                    "http_status": status,
                    "reason": format!("博客返回服务端错误（HTTP {status}），读者当前无法正常访问。"),
                }))
            }
        }
        Err(err) => success(json!({
            "reachable": false,
            "reason": format!("无法连接博客公开地址：{err}"),
        })),
    }
}
