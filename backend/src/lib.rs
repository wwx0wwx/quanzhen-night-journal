pub mod adapters;
pub mod api;
pub mod config;
pub mod db;
pub mod engine;
pub mod error_catalog;
pub mod metrics;
pub mod middleware;
pub mod models;
pub mod response;
pub mod scheduler;
pub mod security;
pub mod state;
pub mod utils;

use crate::middleware::csrf_origin::check_csrf;
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE};
use axum::http::{HeaderValue, Method, Request};
use axum::middleware::{self as axum_mw, Next};
use axum::response::Response;
use axum::Router;
use std::net::SocketAddr;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;

async fn rate_limit_layer(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    if let Some(resp) = state
        .rate_limiter
        .check_request(&req, peer_ip, &state.settings)
    {
        return resp;
    }
    next.run(req).await
}

async fn csrf_layer(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    if let Some(resp) = check_csrf(&req, &state.settings) {
        return resp;
    }
    next.run(req).await
}

fn build_cors(state: &AppState) -> CorsLayer {
    let mut origins: Vec<HeaderValue> = Vec::new();
    for raw in std::iter::once(state.settings.site_base_url.as_str())
        .chain(state.settings.cors_origins.split(','))
    {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(hv) = HeaderValue::from_str(trimmed) {
            origins.push(hv);
        }
    }
    let layer = CorsLayer::new()
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([CONTENT_TYPE, AUTHORIZATION, COOKIE])
        .allow_credentials(true);

    if origins.is_empty() {
        layer.allow_origin(AllowOrigin::mirror_request())
    } else {
        layer.allow_origin(origins)
    }
}

pub fn build_router(state: AppState) -> Router {
    let cors = build_cors(&state);
    Router::new()
        .nest("/api", api::build_api_router())
        .layer(axum_mw::from_fn_with_state(state.clone(), csrf_layer))
        .layer(axum_mw::from_fn_with_state(state.clone(), rate_limit_layer))
        .layer(cors)
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
