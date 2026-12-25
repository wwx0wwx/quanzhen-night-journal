use crate::models::{event_to_dict, row_to_event, Event};
use crate::response::{error, paginated, success};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::Value;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_events))
        .route("/{event_id}", get(get_event))
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(rename = "type")]
    event_type: Option<String>,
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

async fn list_events(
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

    let (total, rows): (i64, Vec<Event>) =
        if let Some(et) = q.event_type.as_deref().filter(|s| !s.trim().is_empty()) {
            let tot: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM events WHERE event_type = ?1",
                    params![et],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let list = conn
            .prepare(
                "SELECT * FROM events WHERE event_type = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
            )
            .ok()
            .and_then(|mut s| {
                s.query_map(params![et, page_size, offset], row_to_event)
                    .ok()
                    .map(|it| it.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default();
            (tot, list)
        } else {
            let tot: i64 = conn
                .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
                .unwrap_or(0);
            let list = conn
                .prepare("SELECT * FROM events ORDER BY id DESC LIMIT ?1 OFFSET ?2")
                .ok()
                .and_then(|mut s| {
                    s.query_map(params![page_size, offset], row_to_event)
                        .ok()
                        .map(|it| it.filter_map(|r| r.ok()).collect())
                })
                .unwrap_or_default();
            (tot, list)
        };

    let items: Vec<Value> = rows.iter().map(event_to_dict).collect();
    paginated(items, total, page, page_size)
}

async fn get_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(event_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Ok(conn) = state.pool.get() else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
    };
    match conn
        .query_row(
            "SELECT * FROM events WHERE id = ?1",
            params![event_id],
            row_to_event,
        )
        .optional()
    {
        Ok(Some(e)) => success(event_to_dict(&e)),
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "event_not_found", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}
