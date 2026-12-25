use crate::engine::story_ledger::StoryLedger;
use crate::engine::world_dm::{
    count_active_facts, list_active_facts, list_recent_marginalia, DmSecretBible,
};
use crate::response::{error, success};
use crate::state::AppState;
use crate::utils::{ensure_text_integrity, log_audit};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/state", get(get_world_state))
        .route("/probe/sync", post(sync_probe_now))
        .route("/inject", post(inject_stone))
}

#[derive(Deserialize)]
struct InjectStoneReq {
    kind: String,
    content: String,
    #[serde(default)]
    circuit: Option<String>,
}

async fn get_world_state(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(persona) = state.persona_engine.get_active_persona().ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "no active persona", None);
    };

    let mut ledger = state
        .config
        .get(&StoryLedger::state_key(persona.id), "")
        .ok()
        .and_then(|raw| StoryLedger::from_json(Some(&raw)))
        .unwrap_or_else(StoryLedger::seed_quanzhen_canon);
    ledger.ensure_v3_physical_seed();

    let bible = state
        .config
        .get(&DmSecretBible::state_key(persona.id), "")
        .ok()
        .and_then(|raw| DmSecretBible::from_json(Some(&raw)))
        .unwrap_or_else(DmSecretBible::seed_quanzhen_volume1);

    let outposts = state.outpost_sensor.summary_stats();
    let notable_outposts = state.outpost_sensor.notable_outposts(24);
    let recent_marginalia = list_recent_marginalia(&state.pool, 10);
    let active_facts = list_active_facts(&state.pool, persona.id, 15);
    let active_facts_count = count_active_facts(&state.pool, persona.id);
    let dm_model_override = state
        .config
        .get("world.dm_model_id", "")
        .unwrap_or_default()
        .trim()
        .to_string();

    success(json!({
        "persona_id": persona.id,
        "persona_name": persona.name,
        "probe_enabled": state.config.get_bool("world.probe_enabled", false),
        "probe_url": state.config.get("world.probe_url", "").unwrap_or_default(),
        "marginalia_enabled": state.config.get_bool("world.marginalia_enabled", true),
        "allow_story_rest": state.config.get_bool("world.allow_story_rest", false),
        "zero_modern_words": state.config.get_bool("qa.zero_modern_words", false),
        "dm_model_override": dm_model_override,
        "volume": bible.current_volume,
        "npc_agendas": bible.npc_agendas,
        "persona_arc": bible.persona_arc,
        "past_volumes": bible.past_volumes,
        "rest_days_remaining": bible.rest_days_remaining,
        "ledger": {
            "active_threads": ledger.active_threads,
            "physical_state": ledger.physical_state,
            "npcs": ledger.npcs,
            "recent_forms": ledger.recent_forms,
            "cooldown_count": ledger.cooldown_motifs.len(),
        },
        "outposts": outposts,
        "notable_outposts": notable_outposts,
        "recent_marginalia": recent_marginalia,
        "active_facts": active_facts,
        "active_facts_count": active_facts_count,
    }))
}

async fn sync_probe_now(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.outpost_sensor.poll_now().await {
        Ok(report) => {
            if let Ok(c) = state.pool.get() {
                log_audit(
                    &c,
                    "user",
                    "world.probe_sync",
                    Some("world"),
                    Some("outposts"),
                    Some(json!(report)),
                    None,
                    "info",
                );
            }
            success(report)
        }
        Err(err) => error(
            StatusCode::BAD_GATEWAY,
            4202,
            format!("probe sync failed: {err}"),
            None,
        ),
    }
}

async fn inject_stone(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<InjectStoneReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(msg) = ensure_text_integrity(&payload.content, "content") {
        return error(StatusCode::UNPROCESSABLE_ENTITY, 1001, msg, None);
    }
    match state.outpost_sensor.inject_admin_stone(
        &payload.kind,
        &payload.content,
        payload.circuit.as_deref(),
    ) {
        Ok(ev) => {
            if let Ok(c) = state.pool.get() {
                log_audit(
                    &c,
                    "user",
                    "world.inject_stone",
                    Some("world"),
                    Some(&ev.id.to_string()),
                    Some(
                        json!({"kind": ev.event_kind, "circuit": ev.circuit, "signal": ev.wuxia_signal}),
                    ),
                    None,
                    "info",
                );
            }
            success(ev)
        }
        Err(err) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            1001,
            err.to_string(),
            None,
        ),
    }
}
