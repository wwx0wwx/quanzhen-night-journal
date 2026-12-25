use crate::engine::persona::PersonaInput;
use crate::models::persona_to_dict;
use crate::response::{error, success, success_status};
use crate::state::AppState;
use crate::utils::log_audit;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_personas).post(create_persona))
        .route(
            "/{persona_id}",
            get(get_persona).put(update_persona).delete(delete_persona),
        )
        .route("/{persona_id}/activate", post(activate_persona))
        .route("/{persona_id}/stability", get(persona_stability))
}

async fn list_personas(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.persona_engine.list() {
        Ok(rows) => {
            let items: Vec<_> = rows.iter().map(persona_to_dict).collect();
            success(json!(items))
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn create_persona(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<PersonaInput>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(msg) = input.validate() {
        return error(StatusCode::BAD_REQUEST, 4001, &msg, None);
    }
    match state.persona_engine.create_persona(&input) {
        Ok(p) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "persona.create",
                    Some("persona"),
                    Some(&p.id.to_string()),
                    Some(json!({"name": p.name})),
                    None,
                    "info",
                );
            }
            success_status(StatusCode::CREATED, persona_to_dict(&p))
        }
        Err(e) => error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None),
    }
}

async fn get_persona(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(persona_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.persona_engine.get(persona_id) {
        Ok(Some(p)) => success(persona_to_dict(&p)),
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "persona_not_found", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn update_persona(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(persona_id): Path<i64>,
    Json(input): Json<PersonaInput>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(msg) = input.validate() {
        return error(StatusCode::BAD_REQUEST, 4001, &msg, None);
    }
    match state.persona_engine.update_persona(persona_id, &input) {
        Ok(Some(p)) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "persona.update",
                    Some("persona"),
                    Some(&p.id.to_string()),
                    Some(json!({"name": p.name})),
                    None,
                    "info",
                );
            }
            success(persona_to_dict(&p))
        }
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "persona_not_found", None),
        Err(e) => error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None),
    }
}

async fn delete_persona(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(persona_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.persona_engine.delete_persona(persona_id) {
        Ok(true) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "persona.delete",
                    Some("persona"),
                    Some(&persona_id.to_string()),
                    None,
                    None,
                    "warning",
                );
            }
            success(json!({"deleted": true, "id": persona_id}))
        }
        Ok(false) => error(StatusCode::NOT_FOUND, 4041, "persona_not_found", None),
        Err(e) => error(StatusCode::BAD_REQUEST, 4001, e.to_string(), None),
    }
}

async fn activate_persona(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(persona_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.persona_engine.set_default(persona_id) {
        Ok(Some(p)) => {
            if let Ok(conn) = state.pool.get() {
                log_audit(
                    &conn,
                    "user",
                    "persona.activate",
                    Some("persona"),
                    Some(&p.id.to_string()),
                    Some(json!({"name": p.name})),
                    None,
                    "info",
                );
            }
            success(persona_to_dict(&p))
        }
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "persona_not_found", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn persona_stability(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(persona_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.persona_engine.get(persona_id) {
        Ok(Some(p)) => {
            let score = state.persona_engine.calculate_stability_score(p.id);
            success(json!({"persona_id": p.id, "stability_score": score}))
        }
        Ok(None) => error(StatusCode::NOT_FOUND, 4041, "persona_not_found", None),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}
