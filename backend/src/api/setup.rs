use crate::engine::memory::MemoryCreateInput;
use crate::engine::persona::PersonaEngine;
use crate::middleware::rate_limit::OptionalPeerIp;
use crate::models::{persona_to_dict, row_to_persona, row_to_user};
use crate::response::{error, success};
use crate::security::auth::{hash_password, is_system_initialized};
use crate::state::AppState;
use crate::utils::{create_seed_posts, load_preset_memories, log_audit};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", get(setup_status))
        .route("/complete", post(setup_complete))
}

#[derive(Deserialize)]
struct SetupCompleteReq {
    new_password: String,
    #[serde(default)]
    site_title: String,
    #[serde(default)]
    site_subtitle: String,
    #[serde(default)]
    site_domain: String,
    #[serde(default)]
    llm_base_url: String,
    #[serde(default)]
    llm_api_key: String,
    #[serde(default)]
    llm_model_id: String,
    #[serde(default)]
    embedding_base_url: String,
    #[serde(default)]
    embedding_api_key: String,
    #[serde(default)]
    embedding_model_id: String,
    #[serde(default)]
    setup_token: String,
}

async fn setup_status(State(state): State<AppState>) -> Response {
    let conn = match state.pool.get() {
        Ok(c) => c,
        Err(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None),
    };
    let admin = conn
        .query_row(
            "SELECT * FROM users WHERE username = 'admin'",
            [],
            row_to_user,
        )
        .optional()
        .ok()
        .flatten();
    let has_default_persona = conn
        .query_row(
            "SELECT id FROM personas WHERE is_default = 1 LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    success(json!({
        "system_initialized": state.config.get_bool("system.initialized", false),
        "admin_initialized": admin.map(|u| u.is_initialized).unwrap_or(false),
        "has_default_persona": has_default_persona,
        "setup_token_required": !state.settings.setup_token.trim().is_empty(),
    }))
}

async fn setup_complete(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(payload): Json<SetupCompleteReq>,
) -> Response {
    if is_system_initialized(&state.pool) {
        return error(
            StatusCode::FORBIDDEN,
            3003,
            "系统已完成初始化，禁止再次执行初始化",
            None,
        );
    }

    // FIX (P0-1): Enforce SETUP_TOKEN if configured in environment.
    let expected_token = state.settings.setup_token.trim();
    if !expected_token.is_empty() {
        let provided = headers
            .get("x-setup-token")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(payload.setup_token.trim());
        let ok = !provided.is_empty()
            && bool::from(provided.as_bytes().ct_eq(expected_token.as_bytes()));
        if !ok {
            return error(StatusCode::FORBIDDEN, 3001, "invalid_setup_token", None);
        }
    }

    if payload.new_password.len() < 8 {
        return error(StatusCode::BAD_REQUEST, 1001, "密码长度至少 8 位", None);
    }

    let Ok(pw_hash) = hash_password(&payload.new_password) else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "hash_failed", None);
    };

    let today = chrono::Utc::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    {
        let Ok(conn) = state.pool.get() else {
            return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "db_error", None);
        };
        let n = conn.execute(
            "UPDATE users SET password_hash = ?1, is_initialized = 1 WHERE username = 'admin'",
            params![pw_hash],
        );
        if n.unwrap_or(0) == 0 {
            return error(StatusCode::NOT_FOUND, 1002, "管理员账户不存在", None);
        }
    }

    let sets = [
        ("site.title", payload.site_title.as_str(), "site", false),
        (
            "site.subtitle",
            payload.site_subtitle.as_str(),
            "site",
            false,
        ),
        ("site.domain", payload.site_domain.as_str(), "site", false),
        ("llm.base_url", payload.llm_base_url.as_str(), "llm", false),
        ("llm.api_key", payload.llm_api_key.as_str(), "llm", true),
        ("llm.model_id", payload.llm_model_id.as_str(), "llm", false),
        (
            "embedding.base_url",
            payload.embedding_base_url.as_str(),
            "embedding",
            false,
        ),
        (
            "embedding.api_key",
            payload.embedding_api_key.as_str(),
            "embedding",
            true,
        ),
        (
            "embedding.model_id",
            payload.embedding_model_id.as_str(),
            "embedding",
            false,
        ),
        ("schedule.days_per_cycle", "1", "schedule", false),
        ("schedule.posts_per_cycle", "1", "schedule", false),
        ("schedule.publish_time", "21:02", "schedule", false),
        (
            "schedule.cycle_anchor_date",
            today.as_str(),
            "schedule",
            false,
        ),
        ("budget.daily_limit_usd", "1.00", "budget", false),
        ("budget.monthly_limit_usd", "20.00", "budget", false),
        ("qa.duplicate_threshold", "0.75", "qa", false),
        ("qa.duplicate_block_threshold", "0.92", "qa", false),
        ("panel.status_text", "{user} 正在守夜", "panel", false),
        ("system.initialized", "1", "system", false),
    ];
    for (k, v, c, enc) in sets {
        if let Err(e) = state.config.set(k, Some(v), Some(c), Some(enc)) {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                5000,
                format!("初始化出错: {e}"),
                None,
            );
        }
    }

    let existing_default = state.pool.get().ok().and_then(|c| {
        c.query_row(
            "SELECT * FROM personas WHERE is_default = 1 LIMIT 1",
            [],
            row_to_persona,
        )
        .optional()
        .ok()
        .flatten()
    });
    let default_persona = match existing_default {
        Some(p) => p,
        None => {
            let input = PersonaEngine::build_default_persona_input(&state.settings);
            let Ok(p) = state.persona_engine.create_persona(&input) else {
                return error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    5000,
                    "persona_seed_failed",
                    None,
                );
            };
            for raw in load_preset_memories(&state.settings, None) {
                let level = raw
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("L1")
                    .to_string();
                let content = raw
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let summary = raw
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| content.chars().take(120).collect());
                let tags = raw
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_else(|| vec!["seed".to_string()]);
                let is_core = raw.get("is_core").and_then(Value::as_bool).unwrap_or(false);
                let mem_in = MemoryCreateInput {
                    persona_id: p.id,
                    level: level.clone(),
                    content,
                    summary,
                    tags,
                    source: "hand_written".to_string(),
                    weight: if level == "L0" { 2.0 } else { 1.5 },
                    time_range_start: None,
                    time_range_end: None,
                    review_status: "reviewed".to_string(),
                    decay_strategy: if is_core { "never" } else { "standard" }.to_string(),
                    is_core,
                };
                let _ = state.memory.create_memory(&mem_in).await;
            }
            p
        }
    };

    let _ = create_seed_posts(&state.pool, &state.settings, Some(default_persona.id));
    let runtime_status = state
        .site_runtime
        .apply()
        .await
        .unwrap_or_else(|_| json!({}));
    state.scheduler.reload();

    let ip = peer.0.map(|ip| ip.to_string());
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "setup.complete",
            Some("system"),
            Some("1"),
            Some(json!({"site_title": payload.site_title})),
            ip.as_deref(),
            "info",
        );
    }

    success(json!({
        "system_initialized": true,
        "default_persona": persona_to_dict(&default_persona),
        "site_runtime": runtime_status,
    }))
}
