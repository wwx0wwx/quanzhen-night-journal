use anyhow::Result;
use reqwest::Client;
use std::time::Duration;

#[derive(Clone)]
pub struct CaddyAdapter {
    client: Client,
    enabled: bool,
    reload_url: String,
}

impl CaddyAdapter {
    pub fn new(enabled: bool, reload_url: String) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            enabled,
            reload_url,
        }
    }

    pub async fn reload(&self, config_text: &str) -> Result<bool> {
        if !self.enabled {
            return Ok(false);
        }
        // Retry briefly during startup when Caddy may still be booting.
        let mut last_err = None;
        for attempt in 0..3 {
            let res = self
                .client
                .post(&self.reload_url)
                .header("Content-Type", "text/caddyfile")
                .body(config_text.to_string())
                .send()
                .await;
            match res {
                Ok(resp) if resp.status().is_success() => return Ok(true),
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    last_err = Some(anyhow::anyhow!("caddy reload HTTP {status}: {body}"));
                }
                Err(e) => {
                    last_err = Some(anyhow::anyhow!("caddy reload error: {e}"));
                }
            }
            if attempt < 2 {
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("caddy reload failed")))
    }
}
