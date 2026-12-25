use crate::response::{error, paginated, success};
use crate::state::AppState;
use crate::utils::log_audit;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/summary", get(cost_summary))
        .route("/records", get(cost_records))
        .route("/budget-status", get(budget_status))
        .route("/wake-up", post(wake_up))
        .route("/hibernate", post(hibernate))
}

#[derive(Deserialize)]
struct SummaryQuery {
    #[serde(default = "default_period")]
    period: String,
}
fn default_period() -> String {
    "month".to_string()
}

#[derive(Deserialize)]
struct RecordsQuery {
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

async fn cost_summary(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<SummaryQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.cost.get_summary(&q.period) {
        Ok(s) => success(s),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn cost_records(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<RecordsQuery>,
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
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM cost_records", [], |r| r.get(0))
        .unwrap_or(0);
    let items: Vec<Value> = conn
        .prepare(
            "SELECT id, task_id, call_type, stage, model_id, token_input, token_output, token_total,
                    cost_estimate, currency, created_at, response_latency_ms
             FROM cost_records ORDER BY id DESC LIMIT ?1 OFFSET ?2",
        )
        .ok()
        .and_then(|mut s| {
            s.query_map(rusqlite::params![page_size, offset], |r| {
                let call_type: String = r.get(2)?;
                let raw_stage: String = r.get(3)?;
                let stage = if raw_stage.is_empty() {
                    call_type.clone()
                } else {
                    raw_stage
                };
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "task_id": r.get::<_, Option<i64>>(1)?,
                    "call_type": call_type,
                    "stage": stage,
                    "model_id": r.get::<_, String>(4)?,
                    "token_input": r.get::<_, i64>(5)?,
                    "token_output": r.get::<_, i64>(6)?,
                    "token_total": r.get::<_, i64>(7)?,
                    "cost_estimate": r.get::<_, f64>(8)?,
                    "currency": r.get::<_, String>(9)?,
                    "created_at": r.get::<_, String>(10)?,
                    "response_latency_ms": r.get::<_, i64>(11)?,
                }))
            })
            .ok()
            .map(|it| it.filter_map(|x| x.ok()).collect())
        })
        .unwrap_or_default();

    paginated(items, total, page, page_size)
}

async fn budget_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.cost.check_budget() {
        Ok(b) => {
            let allowed = !b.is_hibernating && b.remaining > 0.0;
            success(json!({
                "allowed": allowed,
                "remaining": b.remaining,
                "limit": b.limit,
                "daily_spent": b.daily_spent,
                "daily_limit": b.daily_limit,
                "monthly_spent": b.monthly_spent,
                "monthly_limit": b.monthly_limit,
                "is_hibernating": b.is_hibernating,
                "hibernated": b.is_hibernating,
                "daily_cost_usd": b.daily_spent,
                "daily_limit_usd": b.daily_limit,
                "monthly_cost_usd": b.monthly_spent,
                "monthly_limit_usd": b.monthly_limit,
            }))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn wake_up(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(e) = state.cost.wake_up() {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None);
    }
    if let Ok(conn) = state.pool.get() {
        log_audit(
            &conn,
            "user",
            "cost.wake_up",
            Some("budget"),
            None,
            None,
            None,
            "info",
        );
    }
    success(json!({"is_hibernating": false, "hibernated": false}))
}

async fn hibernate(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(e) = state.cost.hibernate() {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None);
    }
    if let Ok(conn) = state.pool.get() {
        log_audit(
            &conn,
            "user",
            "cost.hibernate",
            Some("budget"),
            None,
            None,
            None,
            "warning",
        );
    }
    success(json!({"is_hibernating": true, "hibernated": true}))
}
