use crate::config::Settings;
use crate::db::DbPool;
use crate::models::{row_to_persona, Persona};
use crate::utils::{
    ensure_text_integrity, json_dumps, json_loads_or, load_preset_persona, utcnow_iso,
};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn default_lexicon() -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert(
        "high_cpu".into(),
        "体内灵力激荡不休，像有无数细小电流在经脉间相撞。".into(),
    );
    m.insert(
        "memory_pressure".into(),
        "识海翻涌，旧事与新念一起拥来。".into(),
    );
    m.insert(
        "memory_critical".into(),
        "识海几乎决堤，许多念头挤在一处发烫。".into(),
    );
    m.insert("io_spike".into(), "外界消息像雨点一样敲在门上。".into());
    m.insert(
        "disk_warning".into(),
        "落脚之处已逼仄，连呼吸都带着硬响。".into(),
    );
    m.insert(
        "network_heavy".into(),
        "四野风声不断，像有太多目光正擦过檐角。".into(),
    );
    m.insert("api_slow".into(), "心意传出去很久，回音却迟迟未归。".into());
    m.insert("normal".into(), "呼吸平稳，经脉无波。".into());
    m
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PersonaInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default)]
    pub is_default: Option<bool>,
    #[serde(default)]
    pub identity_setting: String,
    #[serde(default)]
    pub worldview_setting: String,
    #[serde(default)]
    pub language_style: String,
    #[serde(default)]
    pub taboos: Vec<String>,
    #[serde(default)]
    pub sensory_lexicon: HashMap<String, String>,
    #[serde(default = "default_structure")]
    pub structure_preference: String,
    #[serde(default = "default_intensity")]
    pub expression_intensity: String,
    #[serde(default = "default_stability")]
    pub stability_params: Value,
    #[serde(default)]
    pub scene_pool: Vec<HashMap<String, String>>,
}

fn default_true() -> bool {
    true
}
fn default_structure() -> String {
    "medium".to_string()
}
fn default_intensity() -> String {
    "moderate".to_string()
}
fn default_stability() -> Value {
    json!({"temperature_base": 0.7, "temperature_range": [0.3, 1.2]})
}

impl PersonaInput {
    pub fn validate(&self) -> Result<(), String> {
        ensure_text_integrity(&self.name, "name")?;
        ensure_text_integrity(&self.description, "description")?;
        ensure_text_integrity(&self.identity_setting, "identity_setting")?;
        ensure_text_integrity(&self.worldview_setting, "worldview_setting")?;
        ensure_text_integrity(&self.language_style, "language_style")?;
        for (k, v) in &self.sensory_lexicon {
            ensure_text_integrity(k, "sensory_lexicon.key")?;
            ensure_text_integrity(v, "sensory_lexicon.value")?;
        }
        for scene in &self.scene_pool {
            for (k, v) in scene {
                ensure_text_integrity(v, &format!("scene_pool.{k}"))?;
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct PersonaEngine {
    pool: DbPool,
}

impl PersonaEngine {
    pub fn new(pool: DbPool) -> Self {
        Self { pool }
    }

    pub fn build_default_persona_input(settings: &Settings) -> PersonaInput {
        let data = load_preset_persona(settings, None);
        PersonaInput {
            name: data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_string(),
            description: data
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            is_active: true,
            is_default: Some(true),
            identity_setting: data
                .get("identity_setting")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            worldview_setting: data
                .get("worldview_setting")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            language_style: data
                .get("language_style")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            taboos: data
                .get("taboos")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            sensory_lexicon: data
                .get("sensory_lexicon")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default(),
            structure_preference: data
                .get("structure_preference")
                .and_then(Value::as_str)
                .unwrap_or("medium")
                .to_string(),
            expression_intensity: data
                .get("expression_intensity")
                .and_then(Value::as_str)
                .unwrap_or("moderate")
                .to_string(),
            stability_params: data
                .get("stability_params")
                .cloned()
                .unwrap_or_else(default_stability),
            scene_pool: data
                .get("scene_pool")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default(),
        }
    }

    pub fn ensure_seed_persona(&self, settings: &Settings) -> Result<Option<i64>> {
        if self.get_active_persona()?.is_some() {
            return Ok(None);
        }
        let created = self.create_persona(&Self::build_default_persona_input(settings))?;
        Ok(Some(created.id))
    }

    pub fn list(&self) -> Result<Vec<Persona>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare("SELECT * FROM personas ORDER BY id ASC")?;
        let rows = stmt
            .query_map([], row_to_persona)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get(&self, id: i64) -> Result<Option<Persona>> {
        let conn = self.pool.get()?;
        Ok(conn
            .query_row(
                "SELECT * FROM personas WHERE id = ?1",
                params![id],
                row_to_persona,
            )
            .optional()?)
    }

    pub fn get_active_persona(&self) -> Result<Option<Persona>> {
        let conn = self.pool.get()?;
        if let Some(p) = conn
            .query_row(
                "SELECT * FROM personas WHERE is_default = 1 AND is_active = 1 ORDER BY id ASC LIMIT 1",
                [],
                row_to_persona,
            )
            .optional()?
        {
            return Ok(Some(p));
        }
        if let Some(p) = conn
            .query_row(
                "SELECT * FROM personas WHERE is_active = 1 ORDER BY id ASC LIMIT 1",
                [],
                row_to_persona,
            )
            .optional()?
        {
            return Ok(Some(p));
        }
        Ok(conn
            .query_row(
                "SELECT * FROM personas ORDER BY id ASC LIMIT 1",
                [],
                row_to_persona,
            )
            .optional()?)
    }

    pub fn create_persona(&self, input: &PersonaInput) -> Result<Persona> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM personas", [], |r| r.get(0))?;
        let is_default = input.is_default.unwrap_or(false) || count == 0;
        if is_default {
            tx.execute("UPDATE personas SET is_default = 0", [])?;
        }
        let mut lexicon = default_lexicon();
        for (k, v) in &input.sensory_lexicon {
            lexicon.insert(k.clone(), v.clone());
        }
        let now = utcnow_iso();
        tx.execute(
            "INSERT INTO personas (name, description, is_active, is_default, identity_setting, worldview_setting, language_style, taboos, sensory_lexicon, structure_preference, expression_intensity, stability_params, scene_pool, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
            params![
                input.name,
                input.description,
                if input.is_active { 1i64 } else { 0i64 },
                if is_default { 1i64 } else { 0i64 },
                input.identity_setting,
                input.worldview_setting,
                input.language_style,
                json_dumps(&input.taboos),
                json_dumps(&lexicon),
                input.structure_preference,
                input.expression_intensity,
                json_dumps(&input.stability_params),
                json_dumps(&input.scene_pool),
                now,
            ],
        )?;
        let id = tx.last_insert_rowid();
        let persona = tx.query_row(
            "SELECT * FROM personas WHERE id = ?1",
            params![id],
            row_to_persona,
        )?;
        tx.commit()?;
        Ok(persona)
    }

    pub fn update_persona(&self, id: i64, input: &PersonaInput) -> Result<Option<Persona>> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        let exists: Option<i64> = tx
            .query_row("SELECT id FROM personas WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        let mut lexicon = default_lexicon();
        for (k, v) in &input.sensory_lexicon {
            lexicon.insert(k.clone(), v.clone());
        }
        if input.is_default == Some(true) {
            tx.execute("UPDATE personas SET is_default = 0", [])?;
        }
        let now = utcnow_iso();
        tx.execute(
            "UPDATE personas SET
               name = ?2, description = ?3, is_active = ?4, identity_setting = ?5,
               worldview_setting = ?6, language_style = ?7, taboos = ?8, sensory_lexicon = ?9,
               structure_preference = ?10, expression_intensity = ?11, stability_params = ?12,
               scene_pool = ?13, updated_at = ?14
             WHERE id = ?1",
            params![
                id,
                input.name,
                input.description,
                if input.is_active { 1i64 } else { 0i64 },
                input.identity_setting,
                input.worldview_setting,
                input.language_style,
                json_dumps(&input.taboos),
                json_dumps(&lexicon),
                input.structure_preference,
                input.expression_intensity,
                json_dumps(&input.stability_params),
                json_dumps(&input.scene_pool),
                now,
            ],
        )?;
        if input.is_default == Some(true) {
            tx.execute(
                "UPDATE personas SET is_default = 1 WHERE id = ?1",
                params![id],
            )?;
        }
        let persona = tx.query_row(
            "SELECT * FROM personas WHERE id = ?1",
            params![id],
            row_to_persona,
        )?;
        tx.commit()?;
        Ok(Some(persona))
    }

    pub fn delete_persona(&self, id: i64) -> Result<bool> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        let n = tx.execute("DELETE FROM personas WHERE id = ?1", params![id])?;
        if n == 0 {
            return Ok(false);
        }
        let has_default: Option<i64> = tx
            .query_row(
                "SELECT id FROM personas WHERE is_default = 1 LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if has_default.is_none() {
            if let Some(first_id) = tx
                .query_row("SELECT id FROM personas ORDER BY id ASC LIMIT 1", [], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
            {
                tx.execute(
                    "UPDATE personas SET is_default = 1 WHERE id = ?1",
                    params![first_id],
                )?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn set_default(&self, id: i64) -> Result<Option<Persona>> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        let exists: Option<i64> = tx
            .query_row("SELECT id FROM personas WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        tx.execute("UPDATE personas SET is_default = 0", [])?;
        tx.execute(
            "UPDATE personas SET is_default = 1, updated_at = ?2 WHERE id = ?1",
            params![id, utcnow_iso()],
        )?;
        let persona = tx.query_row(
            "SELECT * FROM personas WHERE id = ?1",
            params![id],
            row_to_persona,
        )?;
        tx.commit()?;
        Ok(Some(persona))
    }

    pub fn calculate_stability_score(&self, persona_id: i64) -> f64 {
        let Ok(conn) = self.pool.get() else {
            return 80.0;
        };
        let total_tasks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM generation_tasks WHERE persona_id = ?1",
                params![persona_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if total_tasks == 0 {
            return 80.0;
        }
        let published: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM posts WHERE persona_id = ?1 AND status = 'published'",
                params![persona_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let anti: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM generation_tasks WHERE persona_id = ?1 AND anti_perfection = 1",
                params![persona_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let ratio = published as f64 / total_tasks.max(1) as f64;
        let penalty = anti as f64 / total_tasks.max(1) as f64;
        let score = 55.0 + ratio * 35.0 - penalty * 20.0;
        (score.clamp(0.0, 100.0) * 100.0).round() / 100.0
    }

    pub fn translate_sensory(persona: &Persona, tags: &[String]) -> String {
        let defaults = default_lexicon();
        let lexicon: HashMap<String, String> =
            json_loads_or(&persona.sensory_lexicon, defaults.clone());
        // Strip internal diagnostic tags (e.g. `scope:container`) so they never leak into prompts.
        let meaningful: Vec<&str> = tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty() && !t.starts_with("scope:") && *t != "normal")
            .collect();
        // Suppress repetitive boilerplate when system load is completely normal.
        if meaningful.is_empty() {
            return String::new();
        }
        meaningful
            .into_iter()
            .filter_map(|t| lexicon.get(t).or_else(|| defaults.get(t)).cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }
}
