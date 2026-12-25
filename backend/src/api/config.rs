use crate::engine::config_store::{
    is_secret_key, validate_cross_fields, validate_public_config_entry, ConfigEntryInput,
};
use crate::response::{error, success};
use crate::security::ssrf::validate_outbound_url;
use crate::state::AppState;
use crate::utils::log_audit;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use url::Url;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(get_all_config).put(update_config))
        .route("/status/domain", get(domain_status))
        .route("/reveal", post(reveal_secret))
        .route("/test-llm", post(test_llm))
        .route("/test-embedding", post(test_embedding))
        .route("/{category}", get(get_category_config))
}

#[derive(Deserialize)]
struct ConfigUpdateReq {
    items: Vec<ConfigEntryInput>,
}

#[derive(Deserialize)]
struct RevealReq {
    key: String,
}

#[derive(Deserialize)]
struct TestProviderReq {
    base_url: String,
    api_key: String,
    model_id: String,
}

async fn get_all_config(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.config.as_public_dict(None) {
        Ok(map) => success(map),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn get_category_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(category): Path<String>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.config.as_public_dict(Some(&category)) {
        Ok(map) => success(map),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None),
    }
}

async fn update_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ConfigUpdateReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }

    let mut pending_vals = HashMap::new();
    let mut changed_keys = BTreeSet::new();
    for item in &payload.items {
        if item.key == "panel.port" && state.settings.is_production() {
            return error(
                StatusCode::BAD_REQUEST,
                1001,
                "panel.port is controlled by docker-compose port mapping in production",
                None,
            );
        }
        if let Err(msg) = validate_public_config_entry(item) {
            return error(StatusCode::UNPROCESSABLE_ENTITY, 1001, msg, None);
        }
        if let Some(ref v) = item.value {
            pending_vals.insert(item.key.clone(), v.clone());
        }
        changed_keys.insert(item.key.clone());
    }

    if let Err(msg) = validate_cross_fields(&pending_vals, &state.config) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, 1001, msg, None);
    }

    if let Err(e) = state.config.bulk_update(&payload.items) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, e.to_string(), None);
    }

    if changed_keys.contains("schedule.days_per_cycle")
        || changed_keys.contains("schedule.posts_per_cycle")
    {
        let today = chrono::Utc::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        let _ = state.config.set(
            "schedule.cycle_anchor_date",
            Some(&today),
            Some("schedule"),
            Some(false),
        );
    }

    // FIX: Only reload site runtime when site/hugo/panel keys actually changed!
    let needs_runtime = changed_keys
        .iter()
        .any(|k| k.starts_with("site.") || k.starts_with("hugo.") || k.starts_with("panel."));
    let runtime_status = if needs_runtime {
        state
            .site_runtime
            .apply()
            .await
            .unwrap_or_else(|_| json!({}))
    } else {
        json!({
            "domain": state.config.get("site.domain", "").unwrap_or_default(),
            "enabled": state.config.get_bool("site.domain_enabled", false),
            "status": state.config.get("site.domain_status", "disabled").unwrap_or_default(),
            "reason": state.config.get("site.domain_reason", "").unwrap_or_default(),
            "base_url": state.config.get("hugo.base_url", "/").unwrap_or_default(),
        })
    };

    if changed_keys
        .iter()
        .any(|k| k.starts_with("schedule.") || k.starts_with("backup.") || k.starts_with("world."))
    {
        state.scheduler.reload();
    }

    let sorted_keys: Vec<String> = changed_keys.into_iter().collect();
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "config.update",
            Some("config"),
            None,
            Some(json!({"count": payload.items.len(), "changed_keys": sorted_keys})),
            None,
            "info",
        );
    }

    success(json!({
        "updated": payload.items.len(),
        "site_runtime": runtime_status,
    }))
}

async fn domain_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    success(json!({
        "domain": state.config.get("site.domain", "").unwrap_or_default(),
        "enabled": state.config.get_bool("site.domain_enabled", false),
        "status": state.config.get("site.domain_status", "disabled").unwrap_or_default(),
        "reason": state.config.get("site.domain_reason", "").unwrap_or_default(),
        "checked_at": state.config.get("site.domain_checked_at", "").unwrap_or_default(),
        "base_url": state.config.get("hugo.base_url", "/").unwrap_or_default(),
    }))
}

async fn reveal_secret(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<RevealReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if !is_secret_key(&payload.key) {
        return error(
            StatusCode::BAD_REQUEST,
            1001,
            "only secret keys can be revealed",
            None,
        );
    }
    let val = state.config.get(&payload.key, "").unwrap_or_default();
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "config.reveal_secret",
            Some("config"),
            Some(&payload.key),
            None,
            None,
            "info",
        );
    }
    success(json!({"key": payload.key, "value": val}))
}

fn urls_same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (Url::parse(a.trim()), Url::parse(b.trim())) else {
        return false;
    };
    ua.scheme() == ub.scheme()
        && ua.host_str().map(|s| s.to_ascii_lowercase())
            == ub.host_str().map(|s| s.to_ascii_lowercase())
        && ua.port_or_known_default() == ub.port_or_known_default()
}

/// FIX (Security SSRF + Secret Exfiltration):
/// - If `api_key == "******"`, require `base_url` to share origin with saved provider URL!
/// - Always validate outbound URL against private/loopback/internal IP ranges (unless ALLOW_PRIVATE_UPSTREAM_URLS=true).
async fn test_llm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<TestProviderReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(err) = validate_outbound_url(
        &payload.base_url,
        state.settings.allow_private_upstream_urls,
    )
    .await
    {
        return error(
            StatusCode::BAD_REQUEST,
            1001,
            format!("invalid base_url: {err}"),
            None,
        );
    }
    let api_key = if payload.api_key == "******" {
        let saved_url = state.config.get("llm.base_url", "").unwrap_or_default();
        let dm_url = state
            .config
            .get("world.dm_base_url", "")
            .unwrap_or_default();
        if !dm_url.trim().is_empty() && urls_same_origin(&payload.base_url, &dm_url) {
            state.config.get("world.dm_api_key", "").unwrap_or_default()
        } else if !saved_url.trim().is_empty() && urls_same_origin(&payload.base_url, &saved_url) {
            state.config.get("llm.api_key", "").unwrap_or_default()
        } else {
            return error(
                StatusCode::BAD_REQUEST,
                1001,
                "masked api_key can only be tested against the saved LLM or DM origin",
                None,
            );
        }
    } else {
        payload.api_key
    };
    let disable_thinking = state
        .config
        .get_bool("llm.disable_thinking", state.settings.llm_disable_thinking);
    match state
        .llm
        .test_connection(
            &payload.base_url,
            &api_key,
            &payload.model_id,
            disable_thinking,
        )
        .await
    {
        Ok(res) => success(res),
        Err(err) => error(StatusCode::BAD_GATEWAY, 4201, err.to_string(), None),
    }
}

async fn test_embedding(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<TestProviderReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let norm_url = state.embedding.normalize_base_url(&payload.base_url);
    if let Err(err) =
        validate_outbound_url(&norm_url, state.settings.allow_private_upstream_urls).await
    {
        return error(
            StatusCode::BAD_REQUEST,
            1001,
            format!("invalid base_url: {err}"),
            None,
        );
    }
    let api_key = if payload.api_key == "******" {
        let saved_url = state
            .config
            .get("embedding.base_url", "")
            .unwrap_or_default();
        let norm_saved = state.embedding.normalize_base_url(&saved_url);
        if norm_saved.trim().is_empty() || !urls_same_origin(&norm_url, &norm_saved) {
            return error(
                StatusCode::BAD_REQUEST,
                1001,
                "masked api_key can only be tested against the saved embedding origin",
                None,
            );
        }
        state
            .config
            .get("embedding.api_key", "")
            .unwrap_or_default()
    } else {
        payload.api_key
    };
    let dims = state
        .config
        .get("embedding.dimensions", "1536")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1536);
    success(
        state
            .embedding
            .test_connection(&norm_url, &api_key, &payload.model_id, dims)
            .await,
    )
}
