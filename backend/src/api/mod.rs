pub mod audit;
pub mod auth;
pub mod config;
pub mod cost;
pub mod dashboard;
pub mod events;
pub mod folder_monitors;
pub mod ghost;
pub mod health;
pub mod memories;
pub mod personas;
pub mod posts;
pub mod sensory;
pub mod setup;
pub mod tasks;
pub mod telemetry;
pub mod webhook;
pub mod world;

use crate::state::AppState;
use axum::Router;

pub fn build_api_router() -> Router<AppState> {
    Router::new()
        .nest("/auth", auth::router())
        .nest("/config", config::router())
        .nest("/setup", setup::router())
        .nest("/personas", personas::router())
        .nest("/memories", memories::router())
        .nest("/posts", posts::router())
        .nest("/tasks", tasks::router())
        .nest("/sensory", sensory::router())
        .nest("/events", events::router())
        .nest("/webhook", webhook::router())
        .nest("/telemetry", telemetry::router())
        .nest("/cost", cost::router())
        .nest("/health", health::router())
        .nest("/ghost", ghost::router())
        .nest("/dashboard", dashboard::router())
        .nest("/folder-monitors", folder_monitors::router())
        .nest("/audit", audit::router())
        .nest("/world", world::router())
}
