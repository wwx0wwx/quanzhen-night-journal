use crate::db::DbPool;
use crate::security::encryption::ConfigEncryptor;
use crate::utils::{normalize_cron_expr, utcnow_iso};
use anyhow::{bail, Result};
use cron::Schedule;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use std::sync::OnceLock;
use url::Url;

pub const SECRET_KEYS: &[&str] = &[
    "llm.api_key",
    "embedding.api_key",
    "world.dm_api_key",
    "webhook.auth_token",
    "notify.bearer_token",
];

pub const HIDDEN_KEYS: &[&str] = &["system.encryption_key"];

pub const DEPRECATED_CONFIG_KEYS: &[&str] = &[
    "schedule.posts_per_day",
    "schedule.cron_expression",
    "system.version",
];

/// FIX: Added "backup." so automatic backups can be saved from Settings UI!
/// FIX: Removed "system." so external PUT /api/config can NEVER reset system.initialized
///      or overwrite system.encryption_key!
pub const ALLOWED_PUBLIC_CONFIG_PREFIXES: &[&str] = &[
    "anti_perfection.",
    "backup.",
    "budget.",
    "embedding.",
    "hugo.",
    "llm.",
    "narrative.",
    "notify.",
    "panel.",
    "qa.",
    "schedule.",
    "sensory.",
    "site.",
    "webhook.",
    "world.",
];

pub fn is_secret_key(key: &str) -> bool {
    SECRET_KEYS.contains(&key)
}

pub fn infer_category(key: &str, fallback: &str) -> String {
    let prefix = key.split('.').next().unwrap_or("");
    match prefix {
        "site" | "panel" | "llm" | "embedding" | "schedule" | "backup" | "budget" | "qa"
        | "webhook" | "notify" | "anti_perfection" | "sensory" | "hugo" | "system"
        | "narrative" | "world" => prefix.to_string(),
        _ => fallback.to_string(),
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConfigEntryInput {
    pub key: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default = "default_category")]
    pub category: String,
}

fn default_category() -> String {
    "general".to_string()
}

pub fn validate_public_config_entry(entry: &ConfigEntryInput) -> Result<(), String> {
    if !ALLOWED_PUBLIC_CONFIG_PREFIXES
        .iter()
        .any(|p| entry.key.starts_with(p))
    {
        return Err(format!(
            "config key '{}' is not writable via API",
            entry.key
        ));
    }
    if let Some(ref val) = entry.value {
        if is_secret_key(&entry.key) && val == "******" {
            return Ok(());
        }
        validate_config_value(&entry.key, val)?;
    }
    Ok(())
}

pub fn validate_config_value(key: &str, value: &str) -> Result<(), String> {
    let stripped = value.trim();
    match key {
        "llm.base_url" | "embedding.base_url" | "notify.webhook_url" | "world.dm_base_url"
        | "world.probe_url" => {
            validate_optional_url(key, stripped)?;
        }
        "hugo.base_url" => {
            if stripped != "/" {
                validate_optional_url(key, stripped)?;
            }
        }
        "site.domain" => validate_optional_domain(key, stripped)?,
        "panel.port" => validate_int_range(key, stripped, Some(1024), Some(65535))?,
        "llm.max_tokens" => validate_int_range(key, stripped, Some(512), Some(32000))?,
        "backup.keep_count" => validate_int_range(key, stripped, Some(1), Some(30))?,
        "qa.max_length" => validate_int_range(key, stripped, Some(1), None)?,
        "schedule.days_per_cycle"
        | "schedule.posts_per_cycle"
        | "schedule.sample_interval_minutes"
        | "qa.max_retries"
        | "qa.min_length"
        | "webhook.cooldown_seconds"
        | "anti_perfection.consecutive_max"
        | "anti_perfection.cooldown_hours"
        | "sensory.blind_zone_minutes"
        | "narrative.posts_per_world_year" => validate_int_range(key, stripped, Some(0), None)?,
        "world.probe_poll_minutes" => validate_int_range(key, stripped, Some(5), Some(1440))?,
        k if k.starts_with("narrative.state.")
            || k.starts_with("narrative.ledger.")
            || k.starts_with("narrative.dm_bible.") =>
        {
            return Ok(())
        }
        "budget.daily_limit_usd" | "budget.monthly_limit_usd" => {
            validate_float_range(key, stripped, Some(0.0), None)?
        }
        "qa.duplicate_block_threshold"
        | "qa.duplicate_threshold"
        | "qa.opening_similarity_threshold" => {
            validate_float_range(key, stripped, Some(0.0), Some(1.0))?
        }
        "sensory.cpu_high_threshold"
        | "sensory.mem_high_threshold"
        | "sensory.io_high_threshold" => {
            validate_float_range(key, stripped, Some(0.0), Some(100.0))?
        }
        "budget.is_hibernating"
        | "budget.manual_hibernation"
        | "notify.enabled"
        | "anti_perfection.enabled"
        | "narrative.enabled"
        | "backup.auto_enabled"
        | "backup.include_ghost_weekly"
        | "backup.ghost_weekly_enabled"
        | "llm.disable_thinking"
        | "world.probe_enabled"
        | "world.marginalia_enabled"
        | "world.allow_story_rest"
        | "qa.zero_modern_words" => {
            if !matches!(
                stripped.to_ascii_lowercase().as_str(),
                "0" | "1" | "true" | "false" | "yes" | "no" | "on" | "off"
            ) {
                return Err(format!("{key} must be a boolean-like value"));
            }
        }
        "schedule.publish_time" => {
            static TIME_RE: OnceLock<Regex> = OnceLock::new();
            let re = TIME_RE.get_or_init(|| Regex::new(r"^(?:[01]\d|2[0-3]):[0-5]\d$").unwrap());
            if !re.is_match(stripped) {
                return Err("schedule.publish_time must use HH:MM in 24-hour time".to_string());
            }
        }
        "schedule.review_cron"
        | "schedule.decay_cron"
        | "backup.auto_cron"
        | "backup.ghost_weekly_cron" => validate_cron(key, stripped)?,
        "qa.forbidden_words" | "qa.template_phrases" => {
            let parsed: Value =
                serde_json::from_str(if stripped.is_empty() { "[]" } else { stripped })
                    .map_err(|_| format!("{key} must be a JSON array"))?;
            if !parsed
                .as_array()
                .map(|arr| arr.iter().all(Value::is_string))
                .unwrap_or(false)
            {
                return Err(format!("{key} must be a JSON array of strings"));
            }
        }
        "qa.required_language" => {
            if !matches!(stripped, "zh" | "en" | "any") {
                return Err("qa.required_language must be one of zh, en, any".to_string());
            }
        }
        "qa.required_perspective" => {
            if !matches!(stripped, "first_person" | "any") {
                return Err("qa.required_perspective must be one of first_person, any".to_string());
            }
        }
        "webhook.auth_mode" => {
            if !matches!(stripped, "bearer" | "hmac") {
                return Err("webhook.auth_mode must be bearer or hmac".to_string());
            }
        }
        "sensory.source_mode" if !matches!(stripped, "container" | "host") => {
            return Err("sensory.source_mode must be container or host".to_string());
        }
        _ => {}
    }
    Ok(())
}

pub fn validate_cross_fields(
    pending: &HashMap<String, String>,
    existing: &ConfigStore,
) -> Result<(), String> {
    let get_val = |key: &str| -> String {
        pending
            .get(key)
            .cloned()
            .unwrap_or_else(|| existing.get(key, "").unwrap_or_default())
    };
    let min_len = get_val("qa.min_length")
        .trim()
        .parse::<i64>()
        .unwrap_or(900);
    let max_len = get_val("qa.max_length")
        .trim()
        .parse::<i64>()
        .unwrap_or(5000);
    if min_len > max_len {
        return Err("qa.min_length must be <= qa.max_length".to_string());
    }
    let dup = get_val("qa.duplicate_threshold")
        .trim()
        .parse::<f64>()
        .unwrap_or(0.85);
    let dup_block = get_val("qa.duplicate_block_threshold")
        .trim()
        .parse::<f64>()
        .unwrap_or(0.92);
    if dup > dup_block {
        return Err("qa.duplicate_threshold must be <= qa.duplicate_block_threshold".to_string());
    }
    Ok(())
}

fn validate_optional_url(key: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Ok(());
    }
    let parsed = Url::parse(value).map_err(|_| format!("{key} must be an http(s) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(format!("{key} must be an http(s) URL"));
    }
    Ok(())
}

fn validate_optional_domain(key: &str, value: &str) -> Result<(), String> {
    static DOM_RE: OnceLock<Regex> = OnceLock::new();
    if value.is_empty() {
        return Ok(());
    }
    if value.contains("://") || value.contains('/') || value.contains('@') {
        return Err(format!(
            "{key} must be a bare domain without scheme or path"
        ));
    }
    let re = DOM_RE
        .get_or_init(|| Regex::new(r"^[A-Za-z0-9](?:[A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$").unwrap());
    if !re.is_match(value)
        || value.split('.').any(|part| {
            part.is_empty() || part.starts_with('-') || part.ends_with('-') || part.len() > 63
        })
    {
        return Err(format!("{key} must be a valid domain"));
    }
    Ok(())
}

fn validate_int_range(
    key: &str,
    value: &str,
    min: Option<i64>,
    max: Option<i64>,
) -> Result<(), String> {
    let parsed = value
        .parse::<i64>()
        .map_err(|_| format!("{key} must be an integer"))?;
    if let Some(m) = min {
        if parsed < m {
            return Err(format!("{key} must be >= {m}"));
        }
    }
    if let Some(m) = max {
        if parsed > m {
            return Err(format!("{key} must be <= {m}"));
        }
    }
    Ok(())
}

fn validate_float_range(
    key: &str,
    value: &str,
    min: Option<f64>,
    max: Option<f64>,
) -> Result<(), String> {
    let parsed = value
        .parse::<f64>()
        .map_err(|_| format!("{key} must be a number"))?;
    if !parsed.is_finite() {
        return Err(format!("{key} must be a finite number"));
    }
    if let Some(m) = min {
        if parsed < m {
            return Err(format!("{key} must be >= {m}"));
        }
    }
    if let Some(m) = max {
        if parsed > m {
            return Err(format!("{key} must be <= {m}"));
        }
    }
    Ok(())
}

fn validate_cron(key: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{key} cannot be empty"));
    }
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.len() != 5 {
        return Err(format!("{key} must contain 5 cron fields"));
    }
    let normalized = normalize_cron_expr(value);
    Schedule::from_str(&normalized).map_err(|_| format!("{key} contains invalid cron syntax"))?;
    Ok(())
}

#[derive(Clone)]
pub struct ConfigStore {
    pool: DbPool,
    encryptor: ConfigEncryptor,
}

impl ConfigStore {
    pub fn new(pool: DbPool, encryptor: ConfigEncryptor) -> Self {
        Self { pool, encryptor }
    }

    pub fn encryptor(&self) -> &ConfigEncryptor {
        &self.encryptor
    }

    pub fn get(&self, key: &str, default: &str) -> Result<String> {
        self.get_opt(key)
            .map(|o| o.unwrap_or_else(|| default.to_string()))
    }

    pub fn get_opt(&self, key: &str) -> Result<Option<String>> {
        let conn = self.pool.get()?;
        let row: Option<(Option<String>, i64)> = conn
            .query_row(
                "SELECT value, encrypted FROM system_config WHERE key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((val_opt, encrypted)) = row else {
            return Ok(None);
        };
        let Some(val) = val_opt else {
            return Ok(None);
        };
        if encrypted != 0 && !val.is_empty() {
            let dec = self
                .encryptor
                .decrypt(&val)
                .map_err(|_| anyhow::anyhow!("failed to decrypt config key '{key}'"))?;
            return Ok(Some(dec));
        }
        Ok(Some(val))
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        match self.get_opt(key).ok().flatten() {
            Some(v) => matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
            None => default,
        }
    }

    pub fn get_raw(&self, key: &str) -> Result<Option<(Option<String>, bool, String)>> {
        let conn = self.pool.get()?;
        let row = conn
            .query_row(
                "SELECT value, encrypted, category FROM system_config WHERE key = ?1",
                params![key],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, i64>(1)? != 0,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn set(
        &self,
        key: &str,
        value: Option<&str>,
        category: Option<&str>,
        encrypted: Option<bool>,
    ) -> Result<()> {
        let conn = self.pool.get()?;
        let existing_meta: Option<(String, i64)> = conn
            .query_row(
                "SELECT category, encrypted FROM system_config WHERE key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let fallback_cat = category
            .map(str::to_string)
            .or_else(|| existing_meta.as_ref().map(|(c, _)| c.clone()))
            .unwrap_or_else(|| "general".to_string());
        let resolved_cat = infer_category(key, &fallback_cat);
        let should_encrypt = is_secret_key(key) || encrypted.unwrap_or(false);
        let stored_value: Option<String> = match value {
            None => None,
            Some(v) if should_encrypt && !v.is_empty() => Some(self.encryptor.encrypt(v)?),
            Some(v) => Some(v.to_string()),
        };
        let enc_flag = if should_encrypt { 1i64 } else { 0i64 };
        let now = utcnow_iso();
        conn.execute(
            "INSERT INTO system_config (key, value, encrypted, category, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               encrypted = excluded.encrypted,
               category = excluded.category,
               updated_at = excluded.updated_at",
            params![key, stored_value, enc_flag, resolved_cat, now],
        )?;
        Ok(())
    }

    pub fn bulk_update(&self, items: &[ConfigEntryInput]) -> Result<()> {
        for item in items {
            if is_secret_key(&item.key) && item.value.as_deref() == Some("******") {
                continue;
            }
            self.set(
                &item.key,
                item.value.as_deref(),
                Some(&item.category),
                Some(item.encrypted),
            )?;
        }
        Ok(())
    }

    pub fn as_public_dict(&self, category_filter: Option<&str>) -> Result<BTreeMap<String, Value>> {
        let conn = self.pool.get()?;
        let mut out = BTreeMap::new();
        let rows: Vec<(String, Option<String>, i64, String)> = match category_filter {
            Some(cat) => {
                let mut stmt = conn.prepare(
                    "SELECT key, value, encrypted, category FROM system_config WHERE category = ?1 ORDER BY category, key",
                )?;
                let iter = stmt.query_map(params![cat], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
                iter.filter_map(|r| r.ok()).collect()
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT key, value, encrypted, category FROM system_config ORDER BY category, key",
                )?;
                let iter =
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                iter.filter_map(|r| r.ok()).collect()
            }
        };

        for (key, value_opt, enc, category) in rows {
            if HIDDEN_KEYS.contains(&key.as_str()) {
                continue;
            }
            let display_val: Value = match value_opt {
                None => Value::Null,
                Some(ref raw) if is_secret_key(&key) && !raw.is_empty() => {
                    if enc != 0 {
                        match self.encryptor.decrypt(raw) {
                            Ok(dec) if !dec.is_empty() => Value::String("******".to_string()),
                            Ok(_) => Value::String(String::new()),
                            Err(_) => Value::String("******".to_string()),
                        }
                    } else {
                        Value::String("******".to_string())
                    }
                }
                Some(raw) => Value::String(raw),
            };
            out.insert(
                key,
                json!({
                    "value": display_val,
                    "category": category,
                    "encrypted": enc != 0,
                }),
            );
        }
        Ok(out)
    }

    pub fn purge_deprecated_keys(&self) -> Result<Vec<String>> {
        let conn = self.pool.get()?;
        let mut removed = Vec::new();
        for key in DEPRECATED_CONFIG_KEYS {
            let n = conn.execute("DELETE FROM system_config WHERE key = ?1", params![key])?;
            if n > 0 {
                removed.push((*key).to_string());
            }
        }
        Ok(removed)
    }

    pub fn get_decrypt_error_keys(&self) -> Vec<String> {
        let Ok(conn) = self.pool.get() else {
            return vec![];
        };
        let mut bad = Vec::new();
        if let Ok(mut stmt) =
            conn.prepare("SELECT key, value FROM system_config WHERE encrypted = 1 AND value IS NOT NULL AND value != ''")
        {
            if let Ok(iter) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for row in iter.flatten() {
                    if self.encryptor.decrypt(&row.1).is_err() {
                        bad.push(row.0);
                    }
                }
            }
        }
        bad
    }

    pub fn ensure_default_if_missing(&self, key: &str, value: &str, category: &str) -> Result<()> {
        if self.get_raw(key)?.is_none() {
            self.set(key, Some(value), Some(category), Some(false))?;
        }
        Ok(())
    }

    pub fn validate_import_entry(&self, key: &str, value: Option<&str>) -> Result<()> {
        let entry = ConfigEntryInput {
            key: key.to_string(),
            value: value.map(str::to_string),
            encrypted: is_secret_key(key),
            category: infer_category(key, "general"),
        };
        if let Err(msg) = validate_public_config_entry(&entry) {
            bail!("{msg}");
        }
        Ok(())
    }
}
