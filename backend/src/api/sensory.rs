use crate::models::sensory_to_dict;
use crate::response::{error, success};
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/current", get(current_sensory))
        .route("/history", get(sensory_history))
        .route("/chart-data", get(chart_data))
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default = "default_hours")]
    hours: i64,
    #[serde(default = "default_limit")]
    limit: usize,
}
fn default_hours() -> i64 {
    24
}
fn default_limit() -> usize {
    500
}

async fn current_sensory(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.sensory.sample() {
        Ok(snap) => success(sensory_to_dict(&snap)),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn sensory_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HistoryQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let hours = q.hours.clamp(1, 720);
    let limit = q.limit.clamp(1, 2000);
    match state.sensory.history(hours, limit) {
        Ok(rows) => {
            let items: Vec<Value> = rows.iter().map(sensory_to_dict).collect();
            success(json!(items))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

/// Returns an array of points matching `Sensory.vue` (`chartRows.slice(-24)`)
/// and `SensoryChart.vue` (`item.sampled_at`, `item.cpu_percent`, `item.memory_percent`).
async fn chart_data(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HistoryQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let hours = q.hours.clamp(1, 720);
    let limit = q.limit.clamp(1, 2000);
    let rows = match state.sensory.history(hours, limit) {
        Ok(r) => r,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    };
    let points: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "sampled_at": r.sampled_at,
                "cpu_percent": r.cpu_percent,
                "memory_percent": r.memory_percent,
                "disk_usage_percent": r.disk_usage_percent,
                "load_average": r.load_average,
                "io_read_mb_s": r.io_read_bytes_per_sec.map(|v| (v / (1024.0 * 1024.0) * 100.0).round() / 100.0),
                "io_write_mb_s": r.io_write_bytes_per_sec.map(|v| (v / (1024.0 * 1024.0) * 100.0).round() / 100.0),
                "network_rx_kb_s": r.network_rx_bytes_per_sec.map(|v| (v / 1024.0 * 100.0).round() / 100.0),
                "network_tx_kb_s": r.network_tx_bytes_per_sec.map(|v| (v / 1024.0 * 100.0).round() / 100.0),
            })
        })
        .collect();

    success(json!(points))
}
