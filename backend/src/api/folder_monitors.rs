use crate::response::{error, success, success_status};
use crate::state::AppState;
use crate::utils::{json_dumps, json_loads_or, log_audit, utcnow_iso};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get};
use axum::{Json, Router};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_monitors).post(create_monitor))
        .route("/{monitor_id}", delete(delete_monitor))
}

#[derive(Deserialize)]
struct CreateMonitorReq {
    path: String,
    #[serde(default = "default_file_types")]
    file_types: Vec<String>,
}
fn default_file_types() -> Vec<String> {
    vec!["md".to_string(), "txt".to_string()]
}

async fn list_monitors(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    let items: Vec<Value> = conn
        .prepare("SELECT id, path, is_active, file_types, created_at FROM folder_monitors ORDER BY id DESC")
        .ok()
        .and_then(|mut s| {
            s.query_map([], |r| {
                let ft_raw: String = r.get(3)?;
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "path": r.get::<_, String>(1)?,
                    "is_active": r.get::<_, i64>(2)? != 0,
                    "file_types": json_loads_or::<Value>(&ft_raw, json!(["md", "txt"])),
                    "created_at": r.get::<_, String>(4)?,
                }))
            })
            .ok()
            .map(|it| it.filter_map(|x| x.ok()).collect())
        })
        .unwrap_or_default();
    success(json!(items))
}

async fn create_monitor(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateMonitorReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let path = req.path.trim().to_string();
    if path.is_empty() || path.contains("..") {
        return error(StatusCode::BAD_REQUEST, 4001, "invalid_monitor_path", None);
    }
    let file_types: Vec<String> = req
        .file_types
        .into_iter()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let ft_json = json_dumps(&file_types);
    let now = utcnow_iso();

    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    if let Err(e) = conn.execute(
        "INSERT INTO folder_monitors (path, is_active, file_types, created_at) VALUES (?1, 1, ?2, ?3)",
        params![path, ft_json, now],
    ) {
        return error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None);
    }
    let id = conn.last_insert_rowid();
    drop(conn);

    state
        .folder_monitor
        .reload(tokio::runtime::Handle::current());
    if let Ok(conn) = state.pool.get() {
        log_audit(
            &conn,
            "user",
            "folder_monitor.create",
            Some("folder_monitor"),
            Some(&id.to_string()),
            Some(json!({"path": path, "file_types": file_types})),
            None,
            "info",
        );
    }
    success_status(
        StatusCode::CREATED,
        json!({
            "id": id,
            "path": path,
            "is_active": true,
            "file_types": file_types,
            "created_at": now,
        }),
    )
}

async fn delete_monitor(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(monitor_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    match conn.execute(
        "DELETE FROM folder_monitors WHERE id = ?1",
        params![monitor_id],
    ) {
        Ok(0) => error(
            StatusCode::NOT_FOUND,
            4041,
            "folder_monitor_not_found",
            None,
        ),
        Ok(_) => {
            drop(conn);
            state
                .folder_monitor
                .reload(tokio::runtime::Handle::current());
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "folder_monitor.delete",
                    Some("folder_monitor"),
                    Some(&monitor_id.to_string()),
                    None,
                    None,
                    "warning",
                );
            }
            success(json!({"deleted": true, "id": monitor_id}))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}
