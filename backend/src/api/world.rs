use crate::engine::story_ledger::{temporal_context_for_date, InventoryItem, StoryLedger};
use crate::engine::world_dm::{
    count_active_facts, inscribe_manual_marginalia, list_active_facts, list_marginalia_for_post,
    list_recent_marginalia, update_fact_status, DmSecretBible,
};
use crate::models::{row_to_post, Post};
use crate::response::{error, success};
use crate::state::AppState;
use crate::utils::{ensure_text_integrity, log_audit, utcnow};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/state", get(get_world_state))
        .route("/outposts", get(list_outposts))
        .route("/probe/sync", post(sync_probe_now))
        .route("/inject", post(inject_stone))
        .route("/events/{event_id}", delete(retract_stone))
        .route("/inventory", post(update_inventory))
        .route("/threads/{thread_id}", put(update_thread))
        .route("/marginalia", post(add_marginalia))
        .route("/facts/{fact_id}", put(update_fact))
        .route("/rest", post(set_rest_days))
}

#[derive(Deserialize)]
struct OutpostQuery {
    circuit: Option<String>,
    status: Option<String>,
    q: Option<String>,
    #[serde(default)]
    include_raw: bool,
    #[serde(default = "default_outpost_limit")]
    limit: usize,
}
fn default_outpost_limit() -> usize {
    150
}

#[derive(Deserialize)]
struct InventoryReq {
    action: String,
    name: String,
    #[serde(default)]
    condition: String,
    #[serde(default)]
    quantity: Option<i64>,
    #[serde(default)]
    origin_note: String,
}

#[derive(Deserialize)]
struct ThreadUpdateReq {
    status: Option<String>,
    summary: Option<String>,
    title: Option<String>,
}

#[derive(Deserialize)]
struct MarginaliaReq {
    target_post_id: i64,
    note: String,
    #[serde(default)]
    inscribed_date: Option<String>,
}

#[derive(Deserialize)]
struct FactUpdateReq {
    status: String,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
struct RestDaysReq {
    days: i64,
    #[serde(default)]
    reason: String,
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

async fn list_outposts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<OutpostQuery>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let items = state.outpost_sensor.list_outposts(
        q.circuit.as_deref(),
        q.status.as_deref(),
        q.q.as_deref(),
        q.include_raw,
        q.limit,
    );
    success(json!({ "items": items, "total": items.len() }))
}

async fn retract_stone(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(event_id): Path<i64>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match state.outpost_sensor.retract_admin_stone(event_id) {
        Ok(true) => {
            if let Ok(c) = state.pool.get() {
                log_audit(
                    &c,
                    "user",
                    "world.retract_stone",
                    Some("world"),
                    Some(&event_id.to_string()),
                    None,
                    None,
                    "info",
                );
            }
            success(json!({ "deleted": true }))
        }
        Ok(false) => error(
            StatusCode::NOT_FOUND,
            1002,
            "event not found, not admin_stone, or already consumed",
            None,
        ),
        Err(err) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            err.to_string(),
            None,
        ),
    }
}

async fn update_inventory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<InventoryReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let name = payload.name.trim();
    if name.is_empty() || name.chars().count() > 32 {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            1001,
            "invalid item name",
            None,
        );
    }
    if let Err(msg) = ensure_text_integrity(name, "name") {
        return error(StatusCode::UNPROCESSABLE_ENTITY, 1001, msg, None);
    }
    let Some(persona) = state.persona_engine.get_active_persona().ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "no active persona", None);
    };
    let key = StoryLedger::state_key(persona.id);
    let mut ledger = state
        .config
        .get(&key, "")
        .ok()
        .and_then(|raw| StoryLedger::from_json(Some(&raw)))
        .unwrap_or_else(StoryLedger::seed_quanzhen_canon);
    ledger.ensure_v3_physical_seed();

    match payload.action.trim() {
        "add" => {
            if let Some(existing) = ledger
                .physical_state
                .inventory
                .iter_mut()
                .find(|i| i.name == name)
            {
                existing.status = "carried".to_string();
                if !payload.condition.trim().is_empty() {
                    existing.condition = payload.condition.trim().chars().take(48).collect();
                }
                if payload.quantity.is_some() {
                    existing.quantity = payload.quantity;
                }
                if !payload.origin_note.trim().is_empty() {
                    existing.origin_note = payload.origin_note.trim().chars().take(48).collect();
                }
            } else {
                ledger.physical_state.inventory.push(InventoryItem {
                    name: name.to_string(),
                    condition: payload.condition.trim().chars().take(48).collect(),
                    quantity: payload.quantity,
                    origin_note: if payload.origin_note.trim().is_empty() {
                        "站长录入".to_string()
                    } else {
                        payload.origin_note.trim().chars().take(48).collect()
                    },
                    status: "carried".to_string(),
                });
            }
        }
        "use" | "damage" | "lose" => {
            let Some(existing) = ledger
                .physical_state
                .inventory
                .iter_mut()
                .find(|i| i.name == name)
            else {
                return error(StatusCode::NOT_FOUND, 1002, "item not found", None);
            };
            if payload.action == "use" {
                if let Some(q) = existing.quantity.as_mut() {
                    *q = (*q - 1).max(0);
                    if *q == 0 {
                        existing.status = "used".to_string();
                    }
                } else {
                    existing.status = "used".to_string();
                }
            } else {
                existing.status = if payload.action == "lose" {
                    "lost"
                } else {
                    "damaged"
                }
                .to_string();
            }
        }
        "remove" => {
            let before = ledger.physical_state.inventory.len();
            ledger.physical_state.inventory.retain(|i| i.name != name);
            if ledger.physical_state.inventory.len() == before {
                return error(StatusCode::NOT_FOUND, 1002, "item not found", None);
            }
        }
        _ => {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                1001,
                "invalid action",
                None,
            );
        }
    }

    ledger.physical_state.carried_items = ledger
        .physical_state
        .inventory
        .iter()
        .filter(|i| i.status == "carried")
        .take(8)
        .map(|i| i.name.clone())
        .collect();

    if let Err(err) = state.config.set(
        &key,
        Some(&ledger.to_json()),
        Some("narrative"),
        Some(false),
    ) {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            err.to_string(),
            None,
        );
    }
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "world.update_inventory",
            Some("world"),
            Some(name),
            Some(json!({"action": payload.action})),
            None,
            "info",
        );
    }
    success(json!({ "inventory": ledger.physical_state.inventory }))
}

async fn update_thread(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<String>,
    Json(payload): Json<ThreadUpdateReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(persona) = state.persona_engine.get_active_persona().ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "no active persona", None);
    };
    let key = StoryLedger::state_key(persona.id);
    let mut ledger = state
        .config
        .get(&key, "")
        .ok()
        .and_then(|raw| StoryLedger::from_json(Some(&raw)))
        .unwrap_or_else(StoryLedger::seed_quanzhen_canon);

    let Some(th) = ledger.active_threads.iter_mut().find(|t| t.id == thread_id) else {
        return error(StatusCode::NOT_FOUND, 1002, "thread not found", None);
    };
    if let Some(st) = payload.status.as_deref() {
        if !matches!(st, "active" | "resolved") {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                1001,
                "invalid status",
                None,
            );
        }
        th.status = st.to_string();
    }
    if let Some(sum) = payload.summary.as_deref() {
        if !sum.trim().is_empty() {
            th.summary = sum.trim().chars().take(120).collect();
        }
    }
    if let Some(title) = payload.title.as_deref() {
        if !title.trim().is_empty() {
            th.title = title.trim().chars().take(32).collect();
        }
    }
    let updated = th.clone();
    if let Err(err) = state.config.set(
        &key,
        Some(&ledger.to_json()),
        Some("narrative"),
        Some(false),
    ) {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            err.to_string(),
            None,
        );
    }
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "world.update_thread",
            Some("world"),
            Some(&thread_id),
            Some(json!({"status": updated.status})),
            None,
            "info",
        );
    }
    success(updated)
}

async fn add_marginalia(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<MarginaliaReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    if let Err(msg) = ensure_text_integrity(&payload.note, "note") {
        return error(StatusCode::UNPROCESSABLE_ENTITY, 1001, msg, None);
    }
    let post: Option<Post> = state.pool.get().ok().and_then(|c| {
        c.query_row(
            "SELECT * FROM posts WHERE id = ?1",
            params![payload.target_post_id],
            row_to_post,
        )
        .optional()
        .ok()
        .flatten()
    });
    let Some(post) = post else {
        return error(StatusCode::NOT_FOUND, 1002, "target post not found", None);
    };
    let tc = temporal_context_for_date(utcnow());
    let inscribed_date = payload
        .inscribed_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}·{}", tc.season, tc.solar_term));
    let notes =
        match inscribe_manual_marginalia(&state.pool, post.id, &inscribed_date, &payload.note) {
            Ok(n) => n,
            Err(err) => {
                return error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1001,
                    err.to_string(),
                    None,
                )
            }
        };
    if post.status == "published" {
        let all_notes = list_marginalia_for_post(&state.pool, post.id);
        let _ = state
            .publisher
            .publish_with_marginalia(&post, &all_notes)
            .await;
    }
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "world.inscribe_marginalia",
            Some("post"),
            Some(&post.id.to_string()),
            Some(json!({"inscribed_date": inscribed_date})),
            None,
            "info",
        );
    }
    success(json!({ "target_post_id": post.id, "marginalia": notes }))
}

async fn update_fact(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(fact_id): Path<i64>,
    Json(payload): Json<FactUpdateReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    match update_fact_status(
        &state.pool,
        fact_id,
        &payload.status,
        payload.note.as_deref(),
    ) {
        Ok(true) => {
            if let Ok(c) = state.pool.get() {
                log_audit(
                    &c,
                    "user",
                    "world.update_fact",
                    Some("world"),
                    Some(&fact_id.to_string()),
                    Some(json!({"status": payload.status})),
                    None,
                    "info",
                );
            }
            success(json!({ "updated": true, "status": payload.status }))
        }
        Ok(false) => error(StatusCode::NOT_FOUND, 1002, "fact not found", None),
        Err(err) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            1001,
            err.to_string(),
            None,
        ),
    }
}

async fn set_rest_days(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<RestDaysReq>,
) -> Response {
    if let Err(r) = state.require_user(&headers) {
        return r;
    }
    let Some(persona) = state.persona_engine.get_active_persona().ok().flatten() else {
        return error(StatusCode::NOT_FOUND, 1002, "no active persona", None);
    };
    let key = DmSecretBible::state_key(persona.id);
    let mut bible = state
        .config
        .get(&key, "")
        .ok()
        .and_then(|raw| DmSecretBible::from_json(Some(&raw)))
        .unwrap_or_else(DmSecretBible::seed_quanzhen_volume1);
    bible.rest_days_remaining = payload.days.clamp(0, 5);
    bible.last_rest_reason = payload.reason.trim().chars().take(80).collect();
    if let Err(err) = state
        .config
        .set(&key, Some(&bible.to_json()), Some("narrative"), Some(false))
    {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            err.to_string(),
            None,
        );
    }
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "world.set_rest_days",
            Some("world"),
            Some(&persona.id.to_string()),
            Some(json!({"days": bible.rest_days_remaining, "reason": bible.last_rest_reason})),
            None,
            "info",
        );
    }
    success(json!({
        "rest_days_remaining": bible.rest_days_remaining,
        "last_rest_reason": bible.last_rest_reason,
    }))
}
