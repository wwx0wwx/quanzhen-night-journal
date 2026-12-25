use crate::utils::json_loads_or;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub is_initialized: bool,
    pub totp_enabled: bool,
    pub totp_secret_enc: Option<String>,
    pub totp_pending_secret_enc: Option<String>,
    pub totp_confirmed_at: Option<String>,
    pub recovery_codes_hash: Option<String>,
    pub token_version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Persona {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub is_active: bool,
    pub is_default: bool,
    pub identity_setting: String,
    pub worldview_setting: String,
    pub language_style: String,
    pub taboos: String,
    pub sensory_lexicon: String,
    pub structure_preference: String,
    pub expression_intensity: String,
    pub stability_params: String,
    pub scene_pool: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    pub id: i64,
    pub persona_id: i64,
    pub level: String,
    pub content: String,
    pub summary: String,
    pub tags: String,
    pub source: String,
    pub weight: f64,
    pub time_range_start: Option<String>,
    pub time_range_end: Option<String>,
    pub review_status: String,
    pub decay_strategy: String,
    pub is_core: bool,
    pub created_at: String,
    pub last_accessed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryHit {
    pub id: i64,
    pub level: String,
    pub similarity: f64,
    pub weighted_score: f64,
    pub content: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorySnapshot {
    pub id: i64,
    pub source: String,
    pub sampled_at: String,
    pub cpu_percent: Option<f64>,
    pub memory_percent: Option<f64>,
    pub io_read_bytes: Option<i64>,
    pub io_write_bytes: Option<i64>,
    pub io_read_delta_bytes: Option<i64>,
    pub io_write_delta_bytes: Option<i64>,
    pub io_read_bytes_per_sec: Option<f64>,
    pub io_write_bytes_per_sec: Option<f64>,
    pub disk_usage_percent: Option<f64>,
    pub network_rx_bytes: Option<i64>,
    pub network_tx_bytes: Option<i64>,
    pub network_rx_delta_bytes: Option<i64>,
    pub network_tx_delta_bytes: Option<i64>,
    pub network_rx_bytes_per_sec: Option<f64>,
    pub network_tx_bytes_per_sec: Option<f64>,
    pub sample_interval_seconds: Option<f64>,
    pub load_average: Option<f64>,
    pub api_latency_ms: Option<i64>,
    pub tags: String,
    pub translated_text: String,
    pub persona_id: Option<i64>,
    pub is_in_blind_zone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub event_type: String,
    pub source: String,
    pub raw_payload: String,
    pub normalized_semantic: String,
    pub auth_status: String,
    pub dedup_key: Option<String>,
    pub cooldown_status: String,
    pub created_at: String,
    pub task_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerationTask {
    pub id: i64,
    pub trigger_source: String,
    pub event_id: Option<i64>,
    pub persona_id: i64,
    pub context_snapshot: String,
    pub memory_hits: String,
    pub sensory_snapshot_id: Option<i64>,
    pub prompt_summary: String,
    pub generated_content: Option<String>,
    pub qa_result: String,
    pub retry_count: i64,
    pub max_retries: i64,
    pub token_input: i64,
    pub token_output: i64,
    pub cost_estimate: f64,
    pub status: String,
    pub cold_start: bool,
    pub anti_perfection: bool,
    pub queue_wait_ms: i64,
    pub trace_json: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub post_id: Option<i64>,
    pub acknowledged_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub front_matter: String,
    pub content_markdown: String,
    pub summary: String,
    pub status: String,
    pub persona_id: Option<i64>,
    pub task_id: Option<i64>,
    pub published_at: Option<String>,
    pub revision: i64,
    pub publish_target: String,
    pub digital_stamp: Option<String>,
    pub review_info: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CostRecord {
    pub id: i64,
    pub task_id: Option<i64>,
    pub call_type: String,
    pub stage: String,
    pub model_id: String,
    pub token_input: i64,
    pub token_output: i64,
    pub token_total: i64,
    pub cost_estimate: f64,
    pub currency: String,
    pub created_at: String,
    pub response_latency_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderMonitor {
    pub id: i64,
    pub path: String,
    pub is_active: bool,
    pub file_types: String,
    pub created_at: String,
}

// ── Row Mappers ──────────────────────────────────────────────────────────────

pub fn row_to_user(row: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get("id")?,
        username: row.get("username")?,
        password_hash: row.get("password_hash")?,
        is_initialized: row.get::<_, i64>("is_initialized")? != 0,
        totp_enabled: row.get::<_, i64>("totp_enabled").unwrap_or(0) != 0,
        totp_secret_enc: row.get("totp_secret_enc").unwrap_or(None),
        totp_pending_secret_enc: row.get("totp_pending_secret_enc").unwrap_or(None),
        totp_confirmed_at: row.get("totp_confirmed_at").unwrap_or(None),
        recovery_codes_hash: row.get("recovery_codes_hash").unwrap_or(None),
        token_version: row.get::<_, i64>("token_version").unwrap_or(1),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub fn row_to_persona(row: &rusqlite::Row<'_>) -> rusqlite::Result<Persona> {
    Ok(Persona {
        id: row.get("id")?,
        name: row.get("name")?,
        description: row.get("description")?,
        is_active: row.get::<_, i64>("is_active")? != 0,
        is_default: row.get::<_, i64>("is_default")? != 0,
        identity_setting: row.get("identity_setting")?,
        worldview_setting: row.get("worldview_setting")?,
        language_style: row.get("language_style")?,
        taboos: row.get("taboos")?,
        sensory_lexicon: row.get("sensory_lexicon")?,
        structure_preference: row.get("structure_preference")?,
        expression_intensity: row.get("expression_intensity")?,
        stability_params: row.get("stability_params")?,
        scene_pool: row.get("scene_pool")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub fn row_to_memory(row: &rusqlite::Row<'_>) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: row.get("id")?,
        persona_id: row.get("persona_id")?,
        level: row.get("level")?,
        content: row.get("content")?,
        summary: row.get("summary")?,
        tags: row.get("tags")?,
        source: row.get("source")?,
        weight: row.get("weight")?,
        time_range_start: row.get("time_range_start")?,
        time_range_end: row.get("time_range_end")?,
        review_status: row.get("review_status")?,
        decay_strategy: row.get("decay_strategy")?,
        is_core: row.get::<_, i64>("is_core")? != 0,
        created_at: row.get("created_at")?,
        last_accessed_at: row.get("last_accessed_at")?,
    })
}

pub fn row_to_sensory(row: &rusqlite::Row<'_>) -> rusqlite::Result<SensorySnapshot> {
    Ok(SensorySnapshot {
        id: row.get("id")?,
        source: row.get("source")?,
        sampled_at: row.get("sampled_at")?,
        cpu_percent: row.get("cpu_percent")?,
        memory_percent: row.get("memory_percent")?,
        io_read_bytes: row.get("io_read_bytes")?,
        io_write_bytes: row.get("io_write_bytes")?,
        io_read_delta_bytes: row.get("io_read_delta_bytes").unwrap_or(None),
        io_write_delta_bytes: row.get("io_write_delta_bytes").unwrap_or(None),
        io_read_bytes_per_sec: row.get("io_read_bytes_per_sec").unwrap_or(None),
        io_write_bytes_per_sec: row.get("io_write_bytes_per_sec").unwrap_or(None),
        disk_usage_percent: row.get("disk_usage_percent")?,
        network_rx_bytes: row.get("network_rx_bytes")?,
        network_tx_bytes: row.get("network_tx_bytes")?,
        network_rx_delta_bytes: row.get("network_rx_delta_bytes").unwrap_or(None),
        network_tx_delta_bytes: row.get("network_tx_delta_bytes").unwrap_or(None),
        network_rx_bytes_per_sec: row.get("network_rx_bytes_per_sec").unwrap_or(None),
        network_tx_bytes_per_sec: row.get("network_tx_bytes_per_sec").unwrap_or(None),
        sample_interval_seconds: row.get("sample_interval_seconds").unwrap_or(None),
        load_average: row.get("load_average")?,
        api_latency_ms: row.get("api_latency_ms")?,
        tags: row.get("tags")?,
        translated_text: row.get("translated_text")?,
        persona_id: row.get("persona_id")?,
        is_in_blind_zone: row.get::<_, i64>("is_in_blind_zone")? != 0,
    })
}

pub fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        id: row.get("id")?,
        event_type: row.get("event_type")?,
        source: row.get("source")?,
        raw_payload: row.get("raw_payload")?,
        normalized_semantic: row.get("normalized_semantic")?,
        auth_status: row.get("auth_status")?,
        dedup_key: row.get("dedup_key")?,
        cooldown_status: row.get("cooldown_status")?,
        created_at: row.get("created_at")?,
        task_id: row.get("task_id")?,
    })
}

pub fn row_to_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<GenerationTask> {
    Ok(GenerationTask {
        id: row.get("id")?,
        trigger_source: row.get("trigger_source")?,
        event_id: row.get("event_id")?,
        persona_id: row.get("persona_id")?,
        context_snapshot: row.get("context_snapshot")?,
        memory_hits: row.get("memory_hits")?,
        sensory_snapshot_id: row.get("sensory_snapshot_id")?,
        prompt_summary: row.get("prompt_summary")?,
        generated_content: row.get("generated_content")?,
        qa_result: row.get("qa_result")?,
        retry_count: row.get("retry_count")?,
        max_retries: row.get("max_retries")?,
        token_input: row.get("token_input")?,
        token_output: row.get("token_output")?,
        cost_estimate: row.get("cost_estimate")?,
        status: row.get("status")?,
        cold_start: row.get::<_, i64>("cold_start")? != 0,
        anti_perfection: row.get::<_, i64>("anti_perfection")? != 0,
        queue_wait_ms: row.get::<_, i64>("queue_wait_ms").unwrap_or(0),
        trace_json: row
            .get::<_, String>("trace_json")
            .unwrap_or_else(|_| "[]".to_string()),
        error_code: row.get("error_code").unwrap_or(None),
        error_message: row.get("error_message")?,
        started_at: row.get("started_at")?,
        finished_at: row.get("finished_at")?,
        post_id: row.get("post_id")?,
        acknowledged_at: row.get("acknowledged_at").unwrap_or(None),
    })
}

pub fn row_to_post(row: &rusqlite::Row<'_>) -> rusqlite::Result<Post> {
    Ok(Post {
        id: row.get("id")?,
        title: row.get("title")?,
        slug: row.get("slug")?,
        front_matter: row.get("front_matter")?,
        content_markdown: row.get("content_markdown")?,
        summary: row.get("summary")?,
        status: row.get("status")?,
        persona_id: row.get("persona_id")?,
        task_id: row.get("task_id")?,
        published_at: row.get("published_at")?,
        revision: row.get("revision")?,
        publish_target: row.get("publish_target")?,
        digital_stamp: row.get("digital_stamp")?,
        review_info: row.get("review_info")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

// ── Serializers (100% compatible with existing Vue 3 SPA) ────────────────────

pub fn qa_allows_auto_publish(qa_result: &Value) -> bool {
    let integrity_ok = qa_result
        .get("integrity_ok")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let passed = qa_result
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let risk = qa_result
        .get("risk_level")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    integrity_ok && passed && risk != "high"
}

pub fn build_publish_decision(
    qa_result: &Value,
    review_info: &Value,
    task_status: Option<&str>,
    post_status: Option<&str>,
    has_task: bool,
) -> serde_json::Map<String, Value> {
    let qa_passed = qa_result
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let risk_level = qa_result
        .get("risk_level")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let integrity_ok = qa_result
        .get("integrity_ok")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let qa_auto_passed = qa_allows_auto_publish(qa_result);

    let post_pub = matches!(
        post_status,
        Some("approved" | "publishing" | "published" | "archived")
    );
    let task_pub = matches!(
        task_status,
        Some("ready_to_publish" | "publishing" | "published")
    );
    let task_term_fail = matches!(task_status, Some("failed" | "circuit_open" | "aborted"));

    let human_approval_recorded = review_info
        .get("human_approved")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let legacy_human_approval = has_task
        && !human_approval_recorded
        && task_pub
        && post_pub
        && !qa_auto_passed
        && risk_level == "high";
    let mut human_approved = human_approval_recorded || legacy_human_approval;
    let mut final_publish_allowed = qa_auto_passed || human_approved;
    if !has_task {
        final_publish_allowed = final_publish_allowed || post_pub;
    }

    let (path, reason) = if !has_task {
        ("manual_post", "manual_post_not_bound_to_automatic_qa")
    } else if qa_auto_passed {
        ("qa_auto_passed", "qa_auto_passed")
    } else if human_approval_recorded {
        ("human_approved", "high_risk_content_was_human_approved")
    } else if legacy_human_approval {
        (
            "human_approved_legacy_inferred",
            "high_risk_publish_inferred_from_legacy_terminal_state",
        )
    } else if task_term_fail && post_pub {
        human_approved = true;
        final_publish_allowed = true;
        (
            "human_approved_legacy_inferred",
            "task_failed_but_post_was_published_separately",
        )
    } else if task_status == Some("waiting_human_signoff") {
        (
            "waiting_human_signoff",
            "high_risk_content_waiting_for_human_signoff",
        )
    } else if task_term_fail {
        ("blocked", "task_reached_terminal_failure_before_publish")
    } else {
        ("pending", "publish_decision_not_finalized")
    };

    let mut m = serde_json::Map::new();
    m.insert("qa_passed".into(), json!(qa_passed));
    m.insert("qa_risk_level".into(), json!(risk_level));
    m.insert("risk_level".into(), json!(risk_level));
    m.insert("qa_integrity_ok".into(), json!(integrity_ok));
    m.insert("integrity_ok".into(), json!(integrity_ok));
    m.insert("qa_auto_passed".into(), json!(qa_auto_passed));
    m.insert("human_approved".into(), json!(human_approved));
    m.insert(
        "human_approval_recorded".into(),
        json!(human_approval_recorded),
    );
    m.insert(
        "human_approved_at".into(),
        review_info
            .get("human_approved_at")
            .cloned()
            .unwrap_or(Value::Null),
    );
    m.insert("final_publish_allowed".into(), json!(final_publish_allowed));
    m.insert("publish_decision_path".into(), json!(path));
    m.insert("publish_decision_reason".into(), json!(reason));
    m
}

pub fn persona_to_dict(p: &Persona) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "description": p.description,
        "is_active": p.is_active,
        "is_default": p.is_default,
        "identity_setting": p.identity_setting,
        "worldview_setting": p.worldview_setting,
        "language_style": p.language_style,
        "taboos": json_loads_or::<Value>(&p.taboos, json!([])),
        "sensory_lexicon": json_loads_or::<Value>(&p.sensory_lexicon, json!({})),
        "structure_preference": p.structure_preference,
        "expression_intensity": p.expression_intensity,
        "stability_params": json_loads_or::<Value>(&p.stability_params, json!({})),
        "scene_pool": json_loads_or::<Value>(&p.scene_pool, json!([])),
        "created_at": p.created_at,
        "updated_at": p.updated_at,
    })
}

pub fn memory_to_dict(m: &Memory) -> Value {
    json!({
        "id": m.id,
        "persona_id": m.persona_id,
        "level": m.level,
        "content": m.content,
        "summary": m.summary,
        "tags": json_loads_or::<Value>(&m.tags, json!([])),
        "source": m.source,
        "weight": m.weight,
        "time_range_start": m.time_range_start,
        "time_range_end": m.time_range_end,
        "review_status": m.review_status,
        "decay_strategy": m.decay_strategy,
        "is_core": m.is_core,
        "created_at": m.created_at,
        "last_accessed_at": m.last_accessed_at,
    })
}

pub fn task_to_dict(task: &GenerationTask, post: Option<&Post>) -> Value {
    let qa_result = json_loads_or::<Value>(&task.qa_result, json!({}));
    let review_info = post
        .map(|p| json_loads_or::<Value>(&p.review_info, json!({})))
        .unwrap_or_else(|| json!({}));
    let mut obj = serde_json::Map::new();
    obj.insert("id".into(), json!(task.id));
    obj.insert("status".into(), json!(task.status));
    obj.insert("persona_id".into(), json!(task.persona_id));
    obj.insert("trigger_source".into(), json!(task.trigger_source));
    obj.insert("started_at".into(), json!(task.started_at));
    obj.insert("finished_at".into(), json!(task.finished_at));
    obj.insert("retry_count".into(), json!(task.retry_count));
    obj.insert("max_retries".into(), json!(task.max_retries));
    obj.insert("post_id".into(), json!(task.post_id));
    obj.insert("queue_wait_ms".into(), json!(task.queue_wait_ms));
    obj.insert("error_code".into(), json!(task.error_code));
    obj.insert("error_message".into(), json!(task.error_message));
    obj.insert("acknowledged_at".into(), json!(task.acknowledged_at));
    obj.insert(
        "duplicate_ok".into(),
        qa_result
            .get("duplicate_ok")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_score".into(),
        qa_result
            .get("duplicate_score")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_post_id".into(),
        qa_result
            .get("duplicate_post_id")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_method".into(),
        qa_result
            .get("duplicate_method")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_review_required".into(),
        qa_result
            .get("duplicate_review_required")
            .cloned()
            .unwrap_or(json!(false)),
    );
    obj.insert(
        "language_ok".into(),
        qa_result.get("language_ok").cloned().unwrap_or(Value::Null),
    );
    obj.insert(
        "perspective_ok".into(),
        qa_result
            .get("perspective_ok")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "perspective_reason".into(),
        qa_result
            .get("perspective_reason")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "format_ok".into(),
        qa_result.get("format_ok").cloned().unwrap_or(Value::Null),
    );
    obj.insert(
        "format_reason".into(),
        qa_result
            .get("format_reason")
            .cloned()
            .unwrap_or(Value::Null),
    );
    let decision = build_publish_decision(
        &qa_result,
        &review_info,
        Some(&task.status),
        post.map(|p| p.status.as_str()),
        true,
    );
    obj.extend(decision);
    Value::Object(obj)
}

pub fn post_to_dict(post: &Post, task: Option<&GenerationTask>) -> Value {
    let review_info = json_loads_or::<Value>(&post.review_info, json!({}));
    let qa_result = task
        .map(|t| json_loads_or::<Value>(&t.qa_result, json!({})))
        .unwrap_or_else(|| json!({}));
    let mut obj = serde_json::Map::new();
    obj.insert("id".into(), json!(post.id));
    obj.insert("title".into(), json!(post.title));
    obj.insert("slug".into(), json!(post.slug));
    obj.insert(
        "front_matter".into(),
        json_loads_or::<Value>(&post.front_matter, json!({})),
    );
    obj.insert("content_markdown".into(), json!(post.content_markdown));
    obj.insert("summary".into(), json!(post.summary));
    obj.insert("status".into(), json!(post.status));
    obj.insert("persona_id".into(), json!(post.persona_id));
    obj.insert("task_id".into(), json!(post.task_id));
    obj.insert("published_at".into(), json!(post.published_at));
    obj.insert("revision".into(), json!(post.revision));
    obj.insert("publish_target".into(), json!(post.publish_target));
    obj.insert("digital_stamp".into(), json!(post.digital_stamp));
    obj.insert(
        "review_reason".into(),
        json!(review_info
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("")),
    );
    obj.insert("created_at".into(), json!(post.created_at));
    obj.insert("updated_at".into(), json!(post.updated_at));
    obj.insert(
        "duplicate_ok".into(),
        qa_result
            .get("duplicate_ok")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_score".into(),
        qa_result
            .get("duplicate_score")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_post_id".into(),
        qa_result
            .get("duplicate_post_id")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_method".into(),
        qa_result
            .get("duplicate_method")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "duplicate_review_required".into(),
        qa_result
            .get("duplicate_review_required")
            .cloned()
            .unwrap_or(json!(false)),
    );
    obj.insert(
        "language_ok".into(),
        qa_result.get("language_ok").cloned().unwrap_or(Value::Null),
    );
    obj.insert(
        "perspective_ok".into(),
        qa_result
            .get("perspective_ok")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "perspective_reason".into(),
        qa_result
            .get("perspective_reason")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "format_ok".into(),
        qa_result.get("format_ok").cloned().unwrap_or(Value::Null),
    );
    obj.insert(
        "format_reason".into(),
        qa_result
            .get("format_reason")
            .cloned()
            .unwrap_or(Value::Null),
    );
    obj.insert("task_status".into(), json!(task.map(|t| t.status.as_str())));
    obj.insert(
        "task_error_code".into(),
        json!(task.and_then(|t| t.error_code.as_deref())),
    );
    obj.insert(
        "task_error_message".into(),
        json!(task.and_then(|t| t.error_message.as_deref())),
    );
    obj.insert("queue_wait_ms".into(), json!(task.map(|t| t.queue_wait_ms)));
    let decision = build_publish_decision(
        &qa_result,
        &review_info,
        task.map(|t| t.status.as_str()),
        Some(&post.status),
        task.is_some(),
    );
    obj.extend(decision);
    Value::Object(obj)
}

pub fn event_to_dict(e: &Event) -> Value {
    json!({
        "id": e.id,
        "event_type": e.event_type,
        "source": e.source,
        "raw_payload": json_loads_or::<Value>(&e.raw_payload, json!({})),
        "normalized_semantic": e.normalized_semantic,
        "auth_status": e.auth_status,
        "dedup_key": e.dedup_key,
        "cooldown_status": e.cooldown_status,
        "created_at": e.created_at,
        "task_id": e.task_id,
    })
}

pub fn sensory_to_dict(s: &SensorySnapshot) -> Value {
    let source = if s.source.trim().is_empty() {
        "container"
    } else {
        s.source.trim()
    };
    let scope_label = match source {
        "container" | "container_runtime" => "容器视角（core 进程命名空间）".to_string(),
        "host" => "宿主机视角（已挂载 host root）".to_string(),
        "host_preferred" => "宿主机优先（不可用时回落容器）".to_string(),
        other => format!("自定义采样源：{other}"),
    };
    json!({
        "id": s.id,
        "source": source,
        "scope": source,
        "scope_label": scope_label,
        "sampled_at": s.sampled_at,
        "cpu_percent": s.cpu_percent,
        "memory_percent": s.memory_percent,
        "io_read_bytes": s.io_read_bytes,
        "io_write_bytes": s.io_write_bytes,
        "io_read_delta_bytes": s.io_read_delta_bytes,
        "io_write_delta_bytes": s.io_write_delta_bytes,
        "io_read_bytes_per_sec": s.io_read_bytes_per_sec,
        "io_write_bytes_per_sec": s.io_write_bytes_per_sec,
        "disk_usage_percent": s.disk_usage_percent,
        "network_rx_bytes": s.network_rx_bytes,
        "network_tx_bytes": s.network_tx_bytes,
        "network_rx_delta_bytes": s.network_rx_delta_bytes,
        "network_tx_delta_bytes": s.network_tx_delta_bytes,
        "network_rx_bytes_per_sec": s.network_rx_bytes_per_sec,
        "network_tx_bytes_per_sec": s.network_tx_bytes_per_sec,
        "sample_interval_seconds": s.sample_interval_seconds,
        "load_average": s.load_average,
        "api_latency_ms": s.api_latency_ms,
        "tags": json_loads_or::<Value>(&s.tags, json!([])),
        "translated_text": s.translated_text,
        "persona_id": s.persona_id,
        "is_in_blind_zone": s.is_in_blind_zone,
    })
}
