use crate::adapters::llm::USER_AGENT;
use crate::db::DbPool;
use crate::engine::config_store::ConfigStore;
use crate::security::ssrf::validate_outbound_url;
use crate::utils::{log_audit, utcnow_iso};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;
use tracing::warn;

#[derive(Clone)]
pub struct NotificationManager {
    pool: DbPool,
    config: ConfigStore,
    client: Client,
    allow_private: bool,
}

impl NotificationManager {
    pub fn new(pool: DbPool, config: ConfigStore, allow_private: bool) -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            pool,
            config,
            client,
            allow_private,
        }
    }

    pub async fn send(&self, event_type: &str, title: &str, severity: &str, detail: Value) -> bool {
        if !self.config.get_bool("notify.enabled", false) {
            return false;
        }
        let webhook_url = self
            .config
            .get("notify.webhook_url", "")
            .unwrap_or_default()
            .trim()
            .to_string();
        if webhook_url.is_empty() {
            return false;
        }
        if let Err(err) = validate_outbound_url(&webhook_url, self.allow_private).await {
            warn!("notification URL rejected event_type={event_type}: {err}");
            if let Ok(conn) = self.pool.get() {
                log_audit(
                    &conn,
                    "system",
                    "notify.delivery_failed",
                    Some("notify"),
                    Some(event_type),
                    Some(json!({"error": err.to_string()})),
                    None,
                    "warning",
                );
            }
            return false;
        }
        let bearer = self
            .config
            .get("notify.bearer_token", "")
            .unwrap_or_default();

        let payload = json!({
            "event_type": event_type,
            "title": title,
            "severity": severity,
            "detail": detail,
            "sent_at": utcnow_iso(),
        });

        let backoffs_ms = [500u64, 1500u64];
        let mut last_err = String::new();
        for attempt in 0..=backoffs_ms.len() {
            let mut req = self.client.post(&webhook_url).json(&payload);
            if !bearer.is_empty() && bearer != "******" {
                req = req.bearer_auth(&bearer);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => return true,
                Ok(resp) => {
                    last_err = format!("HTTP {}", resp.status().as_u16());
                }
                Err(err) => {
                    last_err = err.to_string();
                }
            }
            if attempt < backoffs_ms.len() {
                tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
            }
        }
        warn!("notification delivery failed event_type={event_type} error={last_err}");
        if let Ok(conn) = self.pool.get() {
            log_audit(
                &conn,
                "system",
                "notify.delivery_failed",
                Some("notify"),
                Some(event_type),
                Some(json!({"error": last_err})),
                None,
                "warning",
            );
        }
        false
    }
}
