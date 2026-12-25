use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::models::{row_to_event, Event};
use crate::security::webhook_auth::{verify_bearer, verify_hmac};
use crate::utils::{json_dumps, parse_iso, utcnow, utcnow_iso};
use anyhow::Result;
use rusqlite::{params, ErrorCode, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum WebhookError {
    Unauthorized,
    Duplicate,
    Cooling,
    Database(String),
}

#[derive(Clone)]
pub struct EventEngine {
    pool: DbPool,
    config: ConfigStore,
}

impl EventEngine {
    pub fn new(pool: DbPool, config: ConfigStore) -> Self {
        Self { pool, config }
    }

    pub fn create_event(
        &self,
        event_type: &str,
        source: &str,
        payload: &Value,
        semantic_hint: &str,
    ) -> Result<Event> {
        let semantic = if semantic_hint.trim().is_empty() {
            normalize_payload(payload)
        } else {
            semantic_hint.to_string()
        };
        let now = utcnow_iso();
        let conn = self.pool.get()?;
        conn.execute(
            "INSERT INTO events (event_type, source, raw_payload, normalized_semantic, auth_status, dedup_key, cooldown_status, created_at, task_id)
             VALUES (?1, ?2, ?3, ?4, 'passed', NULL, 'ready', ?5, NULL)",
            params![event_type, source, json_dumps(payload), semantic, now],
        )?;
        let id = conn.last_insert_rowid();
        Ok(conn.query_row(
            "SELECT * FROM events WHERE id = ?1",
            params![id],
            row_to_event,
        )?)
    }

    pub fn create_manual_event(
        &self,
        source: &str,
        payload: &Value,
        semantic_hint: &str,
    ) -> Result<Event> {
        self.create_event("manual", source, payload, semantic_hint)
    }

    pub fn create_scheduler_event(
        &self,
        source: &str,
        payload: &Value,
        semantic_hint: &str,
    ) -> Result<Event> {
        self.create_event("scheduler", source, payload, semantic_hint)
    }

    /// Atomic webhook ingestion backed by SQLite UNIQUE partial index on `dedup_key`.
    pub fn handle_webhook(
        &self,
        payload: &Value,
        auth_header: Option<&str>,
        raw_body: &[u8],
        signature_header: Option<&str>,
        timestamp_header: Option<&str>,
    ) -> Result<Event, WebhookError> {
        let mode = self
            .config
            .get("webhook.auth_mode", "bearer")
            .unwrap_or_else(|_| "bearer".to_string());
        let token = self
            .config
            .get("webhook.auth_token", "")
            .unwrap_or_default();
        if token.trim().is_empty() {
            return Err(WebhookError::Unauthorized);
        }
        let authed = if mode == "hmac" {
            verify_hmac(signature_header, raw_body, &token, timestamp_header, 300)
        } else {
            verify_bearer(auth_header, &token)
        };
        if !authed {
            return Err(WebhookError::Unauthorized);
        }

        let cooldown_seconds = self
            .config
            .get("webhook.cooldown_seconds", "1800")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(1800);

        let conn = self
            .pool
            .get()
            .map_err(|e| WebhookError::Database(e.to_string()))?;

        let latest_created: Option<String> = conn
            .query_row(
                "SELECT created_at FROM events WHERE event_type = 'webhook' AND auth_status = 'passed' ORDER BY created_at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| WebhookError::Database(e.to_string()))?;
        if let Some(ts) = latest_created {
            if let Some(dt) = parse_iso(&ts) {
                if (utcnow() - dt).num_seconds() < cooldown_seconds {
                    return Err(WebhookError::Cooling);
                }
            }
        }

        let mut hasher = Sha256::new();
        let canonical = json_dumps(payload);
        hasher.update(canonical.as_bytes());
        let dedup_key = hex::encode(hasher.finalize());
        let source = payload
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("webhook");
        let semantic = normalize_payload(payload);
        let now = utcnow_iso();

        // Atomic insert — unique index `idx_events_webhook_dedup_unique` prevents TOCTOU double trigger!
        let insert_res = conn.execute(
            "INSERT INTO events (event_type, source, raw_payload, normalized_semantic, auth_status, dedup_key, cooldown_status, created_at, task_id)
             VALUES ('webhook', ?1, ?2, ?3, 'passed', ?4, 'ready', ?5, NULL)",
            params![source, canonical, semantic, dedup_key, now],
        );

        match insert_res {
            Ok(_) => {
                let id = conn.last_insert_rowid();
                conn.query_row(
                    "SELECT * FROM events WHERE id = ?1",
                    params![id],
                    row_to_event,
                )
                .map_err(|e| WebhookError::Database(e.to_string()))
            }
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == ErrorCode::ConstraintViolation =>
            {
                Err(WebhookError::Duplicate)
            }
            Err(e) => Err(WebhookError::Database(e.to_string())),
        }
    }
}

fn normalize_payload(payload: &Value) -> String {
    let Some(obj) = payload.as_object() else {
        return payload.to_string();
    };
    obj.iter()
        .map(|(k, v)| {
            if let Some(inner) = v.as_object() {
                let s = inner
                    .iter()
                    .map(|(ik, iv)| format!("{ik}:{iv}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{k} {s}")
            } else {
                format!("{k} {v}")
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}
