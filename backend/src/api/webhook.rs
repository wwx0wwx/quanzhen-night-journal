use crate::engine::event_engine::WebhookError;
use crate::response::{error, success, success_status};
use crate::state::AppState;
use crate::utils::log_audit;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};

pub fn router() -> Router<AppState> {
    Router::new().route("/trigger", post(trigger_webhook))
}

async fn trigger_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let payload: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                return error(StatusCode::BAD_REQUEST, 4001, "invalid_json_body", None);
            }
        }
    };

    let auth_header = headers.get("authorization").and_then(|v| v.to_str().ok());
    let sig_header = headers
        .get("x-webhook-signature")
        .or_else(|| headers.get("x-signature"))
        .and_then(|v| v.to_str().ok());
    let ts_header = headers
        .get("x-webhook-timestamp")
        .or_else(|| headers.get("x-timestamp"))
        .and_then(|v| v.to_str().ok());

    let event =
        match state
            .event_engine
            .handle_webhook(&payload, auth_header, &body, sig_header, ts_header)
        {
            Ok(ev) => ev,
            Err(WebhookError::Unauthorized) => {
                if let Ok(conn) = state.pool.get() {
                    log_audit(
                        &conn,
                        "webhook",
                        "webhook.unauthorized",
                        Some("webhook"),
                        None,
                        None,
                        None,
                        "warning",
                    );
                }
                return error(StatusCode::UNAUTHORIZED, 1004, "webhook_unauthorized", None);
            }
            Err(WebhookError::Duplicate) => {
                return success(json!({"deduplicated": true, "accepted": false}));
            }
            Err(WebhookError::Cooling) => {
                return error(
                    StatusCode::TOO_MANY_REQUESTS,
                    4292,
                    "webhook_cooling_down",
                    None,
                );
            }
            Err(WebhookError::Database(e)) => {
                return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, &e, None);
            }
        };

    let Some(persona) = state.persona_engine.get_active_persona().ok().flatten() else {
        return error(StatusCode::BAD_REQUEST, 4002, "no_active_persona", None);
    };

    let task = match state.orchestrator.create_task(&event, &persona) {
        Ok(t) => t,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    };

    let orch = state.orchestrator.clone();
    let task_id = task.id;
    let event_clone = event.clone();
    tokio::spawn(async move {
        let _ = orch
            .run_existing_task(task_id, Some(event_clone), persona)
            .await;
    });

    success_status(
        StatusCode::ACCEPTED,
        json!({
            "accepted": true,
            "deduplicated": false,
            "event_id": event.id,
            "task_id": task.id,
            "task_status": task.status,
        }),
    )
}
