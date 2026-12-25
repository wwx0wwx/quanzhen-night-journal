use crate::response::{error, success};
use crate::state::AppState;
use crate::utils::log_audit;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path as StdPath, PathBuf};

const MAX_UPLOAD_BYTES: usize = 20 * 1024 * 1024; // 20 MB

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/export", post(export_ghost))
        .route("/backup-database", post(backup_database))
        .route(
            "/preview",
            post(preview_ghost).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES + 1024 * 1024)),
        )
        .route(
            "/import",
            post(import_ghost).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES + 1024 * 1024)),
        )
        .route("/list", get(list_exports))
        .route("/prune", post(prune_exports))
        .route("/database-backups", get(list_database_backups))
        .route("/backup-status", get(backup_status))
        .route("/download/{filename}", get(download_export))
        .route(
            "/download-database-backup/{filename}",
            get(download_database_backup),
        )
        .route("/database-backups/prune", post(prune_database_backups))
        .route(
            "/database-backups/{filename}",
            delete(delete_database_backup),
        )
        .route("/{filename}", delete(delete_export))
}

#[derive(Deserialize)]
struct ExportReq {
    #[serde(default)]
    include_api_keys: bool,
}

#[derive(Deserialize)]
struct PruneQuery {
    #[serde(default = "default_keep")]
    keep: usize,
}
fn default_keep() -> usize {
    10
}

fn safe_child_path(dir: &StdPath, filename: &str) -> Option<PathBuf> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return None;
    }
    let p = StdPath::new(trimmed);
    let mut comps = p.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Some(dir.join(p)),
        _ => None,
    }
}

async fn read_multipart_file(mut mp: Multipart) -> Result<(String, Vec<u8>, bool), String> {
    let mut filename = "upload.ghost".to_string();
    let mut payload: Option<Vec<u8>> = None;
    let mut confirm = true;

    while let Some(field) = mp.next_field().await.map_err(|e| e.to_string())? {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            if let Some(f) = field.file_name() {
                filename = f.to_string();
            }
            let bytes = field.bytes().await.map_err(|e| e.to_string())?;
            if bytes.len() > MAX_UPLOAD_BYTES {
                return Err("upload_too_large".to_string());
            }
            payload = Some(bytes.to_vec());
        } else if name == "confirm" {
            let txt = field.text().await.unwrap_or_default();
            confirm = matches!(
                txt.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            );
        }
    }

    let data = payload.ok_or_else(|| "missing_file".to_string())?;
    Ok((filename, data, confirm))
}

fn file_download_response(path: PathBuf, filename: &str, content_type: &str) -> Response {
    let Ok(bytes) = std::fs::read(&path) else {
        return error(StatusCode::NOT_FOUND, 4041, "file_not_found", None);
    };
    let safe_name: String = filename
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = HeaderValue::from_str(content_type) {
        resp.headers_mut().insert(CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\"")) {
        resp.headers_mut().insert(CONTENT_DISPOSITION, cd);
    }
    resp
}

async fn export_ghost(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let include_keys = if body.is_empty() {
        false
    } else {
        serde_json::from_slice::<ExportReq>(&body)
            .map(|r| r.include_api_keys)
            .unwrap_or(false)
    };
    match state.ghost.export(include_keys) {
        Ok(path) => {
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "ghost.export",
                    Some("ghost"),
                    Some(&filename),
                    Some(json!({"include_api_keys": include_keys, "size_bytes": size})),
                    None,
                    "info",
                );
            }
            success(json!({"filename": filename, "size_bytes": size}))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn backup_database(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let db_path = state.settings.database_path();
    match state.ghost.backup_database(&db_path, false) {
        Ok(path) => {
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "backup.create",
                    Some("backup"),
                    Some(&filename),
                    Some(json!({"size_bytes": size, "automatic": false})),
                    None,
                    "info",
                );
            }
            success(json!({"filename": filename, "size_bytes": size}))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn preview_ghost(
    State(state): State<AppState>,
    headers: HeaderMap,
    mp: Multipart,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let (filename, payload, _) = match read_multipart_file(mp).await {
        Ok(v) => v,
        Err(msg) if msg == "upload_too_large" => {
            return error(StatusCode::PAYLOAD_TOO_LARGE, 4131, &msg, None);
        }
        Err(msg) => return error(StatusCode::BAD_REQUEST, 4001, &msg, None),
    };
    match state.ghost.preview(&filename, &payload) {
        Ok(data) => success(data),
        Err(e) => error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None),
    }
}

async fn import_ghost(
    State(state): State<AppState>,
    headers: HeaderMap,
    mp: Multipart,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let (filename, payload, confirm) = match read_multipart_file(mp).await {
        Ok(v) => v,
        Err(msg) if msg == "upload_too_large" => {
            return error(StatusCode::PAYLOAD_TOO_LARGE, 4131, &msg, None);
        }
        Err(msg) => return error(StatusCode::BAD_REQUEST, 4001, &msg, None),
    };
    match state.ghost.import_ghost(&filename, &payload, confirm) {
        Ok(data) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "ghost.import",
                    Some("ghost"),
                    Some(&filename),
                    Some(data.clone()),
                    None,
                    "warning",
                );
            }
            success(data)
        }
        Err(e) => error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None),
    }
}

async fn list_exports(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.ghost.list_exports() {
        Ok(items) => success(json!(items)),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn list_database_backups(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.ghost.list_database_backups() {
        Ok(items) => success(json!(items)),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn backup_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let enabled = state.config.get_bool("backup.auto_enabled", false);
    let cron = state
        .config
        .get("backup.auto_cron", "0 3 * * *")
        .unwrap_or_else(|_| "0 3 * * *".to_string());
    let keep = state
        .config
        .get("backup.keep", "7")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(7);
    let backups = state.ghost.list_database_backups().unwrap_or_default();
    let latest = backups.first().cloned();
    let latest_auto = backups.iter().find(|b| {
        b.get("filename")
            .and_then(Value::as_str)
            .map(|n| n.starts_with("auto-"))
            .unwrap_or(false)
    });
    let last_auto_at = latest_auto
        .and_then(|b| b.get("created_at").or_else(|| b.get("modified_at")))
        .and_then(Value::as_str)
        .map(str::to_string);
    let last_auto_ok = last_auto_at.is_some();
    let next_run_at = {
        let s = state.scheduler.status().next_backup_at;
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    success(json!({
        "enabled": enabled,
        "auto_enabled": enabled,
        "cron": cron,
        "keep": keep,
        "next_run_at": next_run_at,
        "last_auto_at": last_auto_at,
        "last_auto_ok": last_auto_ok,
        "count": backups.len(),
        "latest": latest,
        "encryption_key_fingerprint": state.encryptor.key_fingerprint(),
    }))
}

async fn download_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(filename): Path<String>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(path) = safe_child_path(state.ghost.ghost_dir(), &filename) else {
        return error(StatusCode::BAD_REQUEST, 4001, "invalid_filename", None);
    };
    file_download_response(path, &filename, "application/zip")
}

async fn download_database_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(filename): Path<String>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(path) = safe_child_path(state.ghost.backup_dir(), &filename) else {
        return error(StatusCode::BAD_REQUEST, 4001, "invalid_filename", None);
    };
    file_download_response(path, &filename, "application/x-sqlite3")
}

async fn delete_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(filename): Path<String>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if safe_child_path(state.ghost.ghost_dir(), &filename).is_none() {
        return error(StatusCode::BAD_REQUEST, 4001, "invalid_filename", None);
    }
    match state.ghost.delete_export(&filename) {
        Some(_) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "ghost.delete",
                    Some("ghost"),
                    Some(&filename),
                    None,
                    None,
                    "warning",
                );
            }
            success(json!({"deleted": true, "filename": filename}))
        }
        None => error(StatusCode::NOT_FOUND, 4041, "file_not_found", None),
    }
}

async fn delete_database_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(filename): Path<String>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if safe_child_path(state.ghost.backup_dir(), &filename).is_none() {
        return error(StatusCode::BAD_REQUEST, 4001, "invalid_filename", None);
    }
    match state.ghost.delete_database_backup(&filename) {
        Some(_) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "backup.delete",
                    Some("backup"),
                    Some(&filename),
                    None,
                    None,
                    "warning",
                );
            }
            success(json!({"deleted": true, "filename": filename}))
        }
        None => error(StatusCode::NOT_FOUND, 4041, "file_not_found", None),
    }
}

async fn prune_exports(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PruneQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.ghost.prune_exports(q.keep.max(1)) {
        Ok(removed) => success(json!({"deleted": removed.len(), "removed_files": removed})),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn prune_database_backups(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<PruneQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.ghost.prune_database_backups(q.keep.max(1)) {
        Ok(removed) => success(json!({"deleted": removed.len(), "removed_files": removed})),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}
