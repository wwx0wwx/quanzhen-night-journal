use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::models::{Persona, SensorySnapshot};
use crate::utils::json_loads_or;
use serde_json::{json, Value};
use std::collections::HashSet;

pub struct AntiPerfectionParams {
    pub temperature: f64,
    pub extra_prompt: String,
}

pub fn should_trigger(
    pool: &DbPool,
    config: &ConfigStore,
    snapshot: Option<&SensorySnapshot>,
) -> bool {
    if !config.get_bool("anti_perfection.enabled", true) {
        return false;
    }
    if let Some(snap) = snapshot {
        let tags: HashSet<String> = json_loads_or::<Vec<String>>(&snap.tags, vec![])
            .into_iter()
            .collect();
        if (tags.contains("memory_critical") && tags.contains("io_spike"))
            || (tags.contains("memory_critical") && tags.contains("high_cpu"))
        {
            return true;
        }
    }
    let Ok(conn) = pool.get() else {
        return false;
    };
    if let Ok(mut stmt) =
        conn.prepare("SELECT tags FROM sensory_snapshots ORDER BY sampled_at DESC LIMIT 3")
    {
        let recent: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .ok()
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default();
        if recent.len() == 3
            && recent.iter().all(|t| {
                json_loads_or::<Vec<String>>(t, vec![])
                    .iter()
                    .any(|x| x == "high_cpu")
            })
        {
            return true;
        }
    }
    // Natural rhythm trigger: keep voice alive on quiet VPSes if the last 6 published tasks were all "smooth".
    if let Ok(mut stmt) = conn.prepare(
        "SELECT anti_perfection FROM generation_tasks WHERE status = 'published' ORDER BY id DESC LIMIT 6",
    ) {
        let recent_ap: Vec<i64> = stmt
            .query_map([], |r| r.get::<_, i64>(0))
            .ok()
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default();
        if recent_ap.len() == 6 && recent_ap.iter().all(|&v| v == 0) {
            return true;
        }
    }
    false
}

pub fn modify_params(persona: &Persona) -> AntiPerfectionParams {
    let params: Value = json_loads_or(
        &persona.stability_params,
        json!({"temperature_base": 0.7, "temperature_range": [0.3, 1.2]}),
    );
    let temp = params
        .get("temperature_range")
        .and_then(Value::as_array)
        .and_then(|arr| arr.last())
        .and_then(Value::as_f64)
        .unwrap_or(1.2);
    AntiPerfectionParams {
        temperature: temp.clamp(0.0, 2.0),
        extra_prompt: "允许出现轻微碎片化、不稳定、意识流式跳接，但仍保持人格一致。".to_string(),
    }
}
