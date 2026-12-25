use crate::engine::memory::MemoryCreateInput;
use crate::models::{memory_to_dict, row_to_memory, Memory};
use crate::response::{error, paginated, success, success_status};
use crate::state::AppState;
use crate::utils::{ensure_text_integrity, json_dumps, log_audit, utcnow_iso};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_memories).post(create_memory))
        .route("/stats", get(memory_stats))
        .route("/search", post(search_memories))
        .route(
            "/{memory_id}",
            get(get_memory).put(update_memory).delete(delete_memory),
        )
        .route("/{memory_id}/promote", post(promote_memory))
}

#[derive(Deserialize)]
struct ListQuery {
    persona_id: Option<i64>,
    level: Option<String>,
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
struct MemoryUpdateInput {
    level: Option<String>,
    content: Option<String>,
    summary: Option<String>,
    tags: Option<Vec<String>>,
    weight: Option<f64>,
    review_status: Option<String>,
    decay_strategy: Option<String>,
    is_core: Option<bool>,
}

#[derive(Deserialize)]
struct SearchInput {
    persona_id: Option<i64>,
    query: String,
    #[serde(default = "default_top_k")]
    top_k: usize,
    #[serde(alias = "level_filter")]
    levels: Option<Vec<String>>,
}
fn default_top_k() -> usize {
    10
}

async fn list_memories(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let page = q.page.max(1);
    let page_size = q.page_size.clamp(1, 200);
    let offset = (page - 1) * page_size;
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };

    let mut clauses: Vec<String> = Vec::new();
    let mut binds: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(pid) = q.persona_id {
        clauses.push(format!("persona_id = ?{}", binds.len() + 1));
        binds.push(rusqlite::types::Value::Integer(pid));
    }
    if let Some(lvl) = q.level.as_deref().filter(|s| !s.trim().is_empty()) {
        clauses.push(format!("level = ?{}", binds.len() + 1));
        binds.push(rusqlite::types::Value::Text(lvl.trim().to_string()));
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let count_sql = format!("SELECT COUNT(*) FROM memories {where_sql}");
    let total: i64 = conn
        .query_row(&count_sql, rusqlite::params_from_iter(binds.iter()), |r| {
            r.get(0)
        })
        .unwrap_or(0);

    let mut query_binds = binds;
    query_binds.push(rusqlite::types::Value::Integer(page_size));
    query_binds.push(rusqlite::types::Value::Integer(offset));
    let data_sql = format!(
        "SELECT * FROM memories {where_sql} ORDER BY id DESC LIMIT ?{} OFFSET ?{}",
        query_binds.len() - 1,
        query_binds.len()
    );
    let rows: Vec<Memory> = conn
        .prepare(&data_sql)
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map(
                rusqlite::params_from_iter(query_binds.iter()),
                row_to_memory,
            )
            .ok()
            .map(|it| it.filter_map(|r| r.ok()).collect())
        })
        .unwrap_or_default();

    let items: Vec<Value> = rows.iter().map(memory_to_dict).collect();
    paginated(items, total, page, page_size)
}

async fn create_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<MemoryCreateInput>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(msg) = ensure_text_integrity(&input.content, "content") {
        return error(StatusCode::BAD_REQUEST, 4001, &msg, None);
    }
    if let Err(msg) = ensure_text_integrity(&input.summary, "summary") {
        return error(StatusCode::BAD_REQUEST, 4001, &msg, None);
    }
    match state.memory.create_memory(&input).await {
        Ok(m) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "memory.create",
                    Some("memory"),
                    Some(&m.id.to_string()),
                    Some(json!({"level": m.level, "persona_id": m.persona_id})),
                    None,
                    "info",
                );
            }
            success_status(StatusCode::CREATED, memory_to_dict(&m))
        }
        Err(e) => error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None),
    }
}

async fn memory_stats(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.memory.stats() {
        Ok(s) => success(s),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn get_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(memory_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    match conn
        .query_row(
            "SELECT * FROM memories WHERE id = ?1",
            params![memory_id],
            row_to_memory,
        )
        .optional()
    {
        Ok(Some(m)) => success(memory_to_dict(&m)),
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "memory_not_found", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn update_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(memory_id): Path<i64>,
    Json(input): Json<MemoryUpdateInput>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Some(ref c) = input.content {
        if let Err(msg) = ensure_text_integrity(c, "content") {
            return error(StatusCode::BAD_REQUEST, 4001, &msg, None);
        }
    }
    if let Some(ref s) = input.summary {
        if let Err(msg) = ensure_text_integrity(s, "summary") {
            return error(StatusCode::BAD_REQUEST, 4001, &msg, None);
        }
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    let existing: Option<Memory> = conn
        .query_row(
            "SELECT * FROM memories WHERE id = ?1",
            params![memory_id],
            row_to_memory,
        )
        .optional()
        .ok()
        .flatten();
    let Some(old) = existing else {
        return error(StatusCode::NOT_FOUND, 4041, "memory_not_found", None);
    };

    let content_changed = input
        .content
        .as_deref()
        .map(|c| c != old.content)
        .unwrap_or(false);
    let level = input.level.unwrap_or(old.level);
    let content = input.content.unwrap_or(old.content);
    let summary = input.summary.unwrap_or(old.summary);
    let tags = input.tags.map(|t| json_dumps(&t)).unwrap_or(old.tags);
    let weight = input.weight.unwrap_or(old.weight).clamp(0.0, 10.0);
    let review_status = input.review_status.unwrap_or(old.review_status);
    let decay_strategy = input.decay_strategy.unwrap_or(old.decay_strategy);
    let is_core = input.is_core.unwrap_or(old.is_core);
    let now = utcnow_iso();

    if let Err(e) = conn.execute(
        "UPDATE memories SET level = ?1, content = ?2, summary = ?3, tags = ?4, weight = ?5,
         review_status = ?6, decay_strategy = ?7, is_core = ?8, last_accessed_at = ?9 WHERE id = ?10",
        params![
            level,
            content,
            summary,
            tags,
            weight,
            review_status,
            decay_strategy,
            i64::from(is_core),
            now,
            memory_id
        ],
    ) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None);
    }
    drop(conn);

    if content_changed {
        let _ = state.memory.embed_and_store(memory_id, &content).await;
    }
    state.memory.invalidate_coherence_cache();

    let updated = state.pool.get().ok().and_then(|c| {
        c.query_row(
            "SELECT * FROM memories WHERE id = ?1",
            params![memory_id],
            row_to_memory,
        )
        .ok()
    });
    match updated {
        Some(m) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "memory.update",
                    Some("memory"),
                    Some(&memory_id.to_string()),
                    Some(json!({"level": m.level, "review_status": m.review_status})),
                    None,
                    "info",
                );
            }
            success(memory_to_dict(&m))
        }
        None => error(StatusCode::NOT_FOUND, 4041, "memory_not_found", None),
    }
}

async fn delete_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(memory_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    let _ = conn.execute(
        "DELETE FROM memory_vectors WHERE memory_id = ?1",
        params![memory_id],
    );
    match conn.execute("DELETE FROM memories WHERE id = ?1", params![memory_id]) {
        Ok(0) => error(StatusCode::NOT_FOUND, 4041, "memory_not_found", None),
        Ok(_) => {
            state.memory.invalidate_coherence_cache();
            log_audit(
                &conn,
                "user",
                "memory.delete",
                Some("memory"),
                Some(&memory_id.to_string()),
                None,
                None,
                "warning",
            );
            success(json!({"deleted": true, "id": memory_id}))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn promote_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(memory_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.memory.promote(memory_id) {
        Ok(Some(m)) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "memory.promote",
                    Some("memory"),
                    Some(&memory_id.to_string()),
                    Some(json!({"level": m.level})),
                    None,
                    "info",
                );
            }
            success(memory_to_dict(&m))
        }
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "memory_not_found", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn search_memories(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<SearchInput>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let persona_id = match input.persona_id {
        Some(pid) => pid,
        None => match state.persona_engine.get_active_persona() {
            Ok(Some(p)) => p.id,
            _ => return success(json!([])),
        },
    };
    let top_k = input.top_k.clamp(1, 50);
    let hits = state
        .memory
        .search(
            &input.query,
            persona_id,
            top_k,
            input.levels.as_deref(),
            &[],
        )
        .await;
    success(json!(hits))
}
