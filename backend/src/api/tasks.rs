use crate::models::{row_to_persona, row_to_post, row_to_task, task_to_dict, GenerationTask, Post};
use crate::response::{error, paginated, success};
use crate::state::AppState;
use crate::utils::utcnow_iso;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_tasks))
        .route("/trigger", post(trigger_task))
        .route("/dismiss-all", post(dismiss_all))
        .route("/{task_id}", get(get_task))
        .route("/{task_id}/abort", post(abort_task))
        .route("/{task_id}/approve", post(approve_task))
        .route("/{task_id}/trace", get(task_trace))
        .route("/{task_id}/dismiss", post(dismiss_task))
}

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
    #[serde(default = "default_page")]
    page: i64,
    #[serde(default = "default_page_size")]
    page_size: i64,
}
fn default_page() -> i64 {
    1
}
fn default_page_size() -> i64 {
    20
}

#[derive(Deserialize)]
struct TriggerQuery {
    #[serde(default)]
    sync: bool,
}

#[derive(Deserialize)]
struct TriggerReq {
    #[serde(default = "default_manual")]
    #[allow(dead_code)]
    trigger_source: String,
    persona_id: Option<i64>,
    #[serde(default)]
    semantic_hint: String,
    #[serde(default)]
    payload: Value,
}
fn default_manual() -> String {
    "manual".to_string()
}

#[derive(Deserialize)]
struct ApproveReq {
    #[serde(default = "default_true")]
    publish_immediately: bool,
}
fn default_true() -> bool {
    true
}

fn load_post(state: &AppState, post_id: Option<i64>) -> Option<Post> {
    let pid = post_id?;
    state
        .pool
        .get()
        .ok()?
        .query_row(
            "SELECT * FROM posts WHERE id = ?1",
            params![pid],
            row_to_post,
        )
        .optional()
        .ok()?
}

async fn list_tasks(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let page = q.page.max(1);
    let page_size = q.page_size.clamp(1, 100);
    let offset = (page - 1) * page_size;
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };

    let (total, rows): (i64, Vec<GenerationTask>) = if let Some(st) =
        q.status.as_deref().filter(|s| !s.trim().is_empty())
    {
        let tot: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM generation_tasks WHERE status = ?1",
                params![st],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let list = conn
            .prepare("SELECT * FROM generation_tasks WHERE status = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3")
            .ok()
            .and_then(|mut s| {
                s.query_map(params![st, page_size, offset], row_to_task)
                    .ok()
                    .map(|it| it.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default();
        (tot, list)
    } else {
        let tot: i64 = conn
            .query_row("SELECT COUNT(*) FROM generation_tasks", [], |r| r.get(0))
            .unwrap_or(0);
        let list = conn
            .prepare("SELECT * FROM generation_tasks ORDER BY id DESC LIMIT ?1 OFFSET ?2")
            .ok()
            .and_then(|mut s| {
                s.query_map(params![page_size, offset], row_to_task)
                    .ok()
                    .map(|it| it.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default();
        (tot, list)
    };
    drop(conn);

    let items: Vec<Value> = rows
        .iter()
        .map(|t| {
            let p = load_post(&state, t.post_id);
            task_to_dict(t, p.as_ref())
        })
        .collect();
    paginated(items, total, page, page_size)
}

async fn get_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(task) = state.orchestrator.get_task(task_id).ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "任务不存在", None);
    };
    let post = load_post(&state, task.post_id);
    let mut data = task_to_dict(&task, post.as_ref());
    if let Some(obj) = data.as_object_mut() {
        obj.insert("trace".into(), state.orchestrator.get_trace(&task));
    }
    success(data)
}

/// Asynchronous by default (avoids reverse proxy timeout); pass `?sync=true` to await completion.
async fn trigger_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TriggerQuery>,
    body: Bytes,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let payload: TriggerReq = if body.is_empty() {
        TriggerReq {
            trigger_source: default_manual(),
            persona_id: None,
            semantic_hint: String::new(),
            payload: Value::Null,
        }
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                return error(StatusCode::BAD_REQUEST, 4001, "invalid_json_body", None);
            }
        }
    };
    let body_val = if payload.payload.is_null() {
        json!({})
    } else {
        payload.payload
    };
    let Ok(event) =
        state
            .event_engine
            .create_manual_event("manual", &body_val, &payload.semantic_hint)
    else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            "event_create_failed",
            None,
        );
    };

    let persona = if let Some(pid) = payload.persona_id {
        state.pool.get().ok().and_then(|c| {
            c.query_row(
                "SELECT * FROM personas WHERE id = ?1",
                params![pid],
                row_to_persona,
            )
            .optional()
            .ok()
            .flatten()
        })
    } else {
        state.persona_engine.get_active_persona().ok().flatten()
    };
    let Some(persona) = persona else {
        return error(StatusCode::BAD_REQUEST, 1001, "no_active_persona", None);
    };

    let Ok(task) = state.orchestrator.create_task(&event, &persona) else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            "task_create_failed",
            None,
        );
    };

    if q.sync {
        return match state
            .orchestrator
            .run_existing_task(task.id, Some(event), persona)
            .await
        {
            Ok(done) => {
                success(json!({"id": done.id, "status": done.status, "post_id": done.post_id}))
            }
            Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
        };
    }

    let orch = state.orchestrator.clone();
    let tid = task.id;
    tokio::spawn(async move {
        let _ = orch.run_existing_task(tid, Some(event), persona).await;
    });
    success(json!({"id": task.id, "status": task.status, "post_id": task.post_id}))
}

async fn abort_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.orchestrator.abort_task(task_id).await {
        Ok(Some(t)) => success(json!({"id": t.id, "status": t.status})),
        Ok(None) => error(StatusCode::NOT_FOUND, 1002, "任务不存在", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn approve_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<i64>,
    body: Bytes,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let publish_immediately = if body.is_empty() {
        true
    } else {
        serde_json::from_slice::<ApproveReq>(&body)
            .map(|r| r.publish_immediately)
            .unwrap_or(true)
    };
    match state
        .orchestrator
        .approve_task(task_id, publish_immediately)
        .await
    {
        Ok(Some(t)) => success(json!({"id": t.id, "status": t.status, "post_id": t.post_id})),
        Ok(None) => error(StatusCode::NOT_FOUND, 1002, "任务不存在", None),
        Err(msg) if msg == "invalid_transition" => error(
            StatusCode::CONFLICT,
            1001,
            "任务当前状态不允许人工签发",
            None,
        ),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e, None),
    }
}

async fn task_trace(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(task) = state.orchestrator.get_task(task_id).ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "任务不存在", None);
    };
    success(state.orchestrator.get_trace(&task))
}

async fn dismiss_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(task) = state.orchestrator.get_task(task_id).ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "任务不存在", None);
    };
    if !matches!(task.status.as_str(), "failed" | "circuit_open") {
        return error(
            StatusCode::CONFLICT,
            1001,
            "只能忽略失败或熔断状态的任务",
            None,
        );
    }
    let now = utcnow_iso();
    if let Ok(conn) = state.pool.get() {
        let _ = conn.execute(
            "UPDATE generation_tasks SET acknowledged_at = ?2 WHERE id = ?1",
            params![task_id, now],
        );
    }
    success(json!({"id": task_id, "acknowledged_at": now}))
}

async fn dismiss_all(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let now = utcnow_iso();
    let count = state
        .pool
        .get()
        .ok()
        .and_then(|c| {
            c.execute(
                "UPDATE generation_tasks SET acknowledged_at = ?1
                 WHERE status IN ('failed', 'circuit_open') AND acknowledged_at IS NULL",
                params![now],
            )
            .ok()
        })
        .unwrap_or(0);
    success(json!({"dismissed": count}))
}
