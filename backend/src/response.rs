use crate::error_catalog::{get_error, key_for_code};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};

pub fn success<T: Serialize>(data: T) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "code": 0,
            "message": "ok",
            "data": data,
        })),
    )
        .into_response()
}

pub fn success_status<T: Serialize>(status: StatusCode, data: T) -> Response {
    (
        status,
        Json(json!({
            "code": 0,
            "message": "ok",
            "data": data,
        })),
    )
        .into_response()
}

pub fn error(
    status: StatusCode,
    code: i32,
    message: impl Into<String>,
    data: Option<Value>,
) -> Response {
    let msg = message.into();
    let message_key = key_for_code(code);
    (
        status,
        Json(json!({
            "code": code,
            "message": msg,
            "message_key": message_key,
            "data": data,
        })),
    )
        .into_response()
}

pub fn error_with_key(
    status: StatusCode,
    code: i32,
    message: impl Into<String>,
    message_key: impl Into<String>,
    data: Option<Value>,
) -> Response {
    let msg = message.into();
    let mk = message_key.into();
    (
        status,
        Json(json!({
            "code": code,
            "message": msg,
            "message_key": mk,
            "data": data,
        })),
    )
        .into_response()
}

pub fn fail(error_id: &str) -> Response {
    let meta = get_error(error_id);
    let status = StatusCode::from_u16(meta.http_status).unwrap_or(StatusCode::BAD_REQUEST);
    error_with_key(status, meta.code, error_id, meta.key, None)
}

pub fn fail_with_status(error_id: &str, status: StatusCode, message: Option<&str>) -> Response {
    let meta = get_error(error_id);
    error_with_key(
        status,
        meta.code,
        message.unwrap_or(error_id),
        meta.key,
        None,
    )
}

pub fn paginated<T: Serialize>(items: Vec<T>, total: i64, page: i64, page_size: i64) -> Response {
    success(json!({
        "items": items,
        "total": total,
        "page": page,
        "page_size": page_size,
    }))
}
