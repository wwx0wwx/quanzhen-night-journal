use crate::adapters::llm::USER_AGENT;
use reqwest::Client;
use rusqlite::types::ValueRef;
use serde_json::{json, Value};
use std::time::Duration;
use thiserror::Error;
use url::Url;

#[derive(Debug, Error)]
pub enum EmbeddingError {
    #[error("embedding_not_configured")]
    NotConfigured,
    #[error("http_{0}")]
    HttpStatus(u16),
    #[error("{0}")]
    Transport(String),
    #[error("embedding_response_invalid")]
    InvalidResponse,
}

#[derive(Clone)]
pub struct EmbeddingAdapter {
    client: Client,
}

impl Default for EmbeddingAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl EmbeddingAdapter {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(4)
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { client }
    }

    pub fn normalize_base_url(&self, base_url: &str) -> String {
        let trimmed = base_url.trim().trim_end_matches('/');
        if let Ok(parsed) = Url::parse(trimmed) {
            if parsed.host_str() == Some("api.siliconflow.cn")
                && (parsed.path().is_empty() || parsed.path() == "/")
            {
                return format!("{trimmed}/v1");
            }
        }
        trimmed.to_string()
    }

    pub fn config_hint(&self, base_url: &str) -> Option<Value> {
        let trimmed = base_url.trim().trim_end_matches('/');
        if let Ok(parsed) = Url::parse(trimmed) {
            if parsed.host_str() == Some("api.siliconflow.cn")
                && (parsed.path().is_empty() || parsed.path() == "/")
            {
                return Some(json!({
                    "status": "warning",
                    "detail": "siliconflow_base_url_missing_v1",
                    "suggested_base_url": format!("{trimmed}/v1"),
                }));
            }
        }
        None
    }

    pub async fn embed(
        &self,
        base_url: &str,
        api_key: &str,
        model_id: &str,
        texts: &[String],
        dimensions: usize,
    ) -> Result<Vec<Vec<f32>>, EmbeddingError> {
        if base_url.trim().is_empty() || api_key.trim().is_empty() || model_id.trim().is_empty() {
            return Err(EmbeddingError::NotConfigured);
        }
        let normalized = self.normalize_base_url(base_url);
        let url = format!("{normalized}/embeddings");

        // FIX: actually pass `dimensions` when > 0 to avoid 4096-dim bloat.
        let mut payload = json!({
            "model": model_id,
            "input": texts,
        });
        if dimensions > 0 {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("dimensions".to_string(), json!(dimensions));
            }
        }

        match self.send_embed(&url, api_key, &payload).await {
            Ok(vecs) => Ok(vecs),
            Err((status, body)) if (status == 400 || status == 422) && dimensions > 0 => {
                let lower = body.to_ascii_lowercase();
                if lower.contains("dimension") {
                    let fallback_payload = json!({
                        "model": model_id,
                        "input": texts,
                    });
                    self.send_embed(&url, api_key, &fallback_payload)
                        .await
                        .map_err(|(s, _)| EmbeddingError::HttpStatus(s))
                } else {
                    Err(EmbeddingError::HttpStatus(status))
                }
            }
            Err((0, msg)) => Err(EmbeddingError::Transport(msg)),
            Err((status, _)) => Err(EmbeddingError::HttpStatus(status)),
        }
    }

    async fn send_embed(
        &self,
        url: &str,
        api_key: &str,
        payload: &Value,
    ) -> Result<Vec<Vec<f32>>, (u16, String)> {
        let resp = self
            .client
            .post(url)
            .bearer_auth(api_key)
            .json(payload)
            .send()
            .await
            .map_err(|e| (0, e.to_string()))?;

        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let body = resp.text().await.unwrap_or_default();
            return Err((status, body));
        }

        let data: Value = resp.json().await.map_err(|e| (0, e.to_string()))?;
        let items = data
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| (0, "embedding_response_invalid".to_string()))?;

        let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(items.len());
        for (pos, item) in items.iter().enumerate() {
            let idx = item
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(pos as u64) as usize;
            let vec_arr = item
                .get("embedding")
                .and_then(Value::as_array)
                .ok_or_else(|| (0, "embedding_response_invalid".to_string()))?;
            let floats: Vec<f32> = vec_arr
                .iter()
                .filter_map(|v| v.as_f64().map(|f| f as f32))
                .collect();
            if floats.is_empty() {
                return Err((0, "embedding_response_invalid".to_string()));
            }
            indexed.push((idx, floats));
        }
        indexed.sort_by_key(|(i, _)| *i);
        Ok(indexed.into_iter().map(|(_, v)| v).collect())
    }

    pub async fn test_connection(
        &self,
        base_url: &str,
        api_key: &str,
        model_id: &str,
        dimensions: usize,
    ) -> Value {
        match self
            .embed(
                base_url,
                api_key,
                model_id,
                &["embedding probe".to_string()],
                dimensions,
            )
            .await
        {
            Ok(vecs) => json!({
                "dimensions": vecs.first().map(|v| v.len()).unwrap_or(0),
            }),
            Err(err) => json!({
                "status": "error",
                "reason": err.to_string(),
            }),
        }
    }
}

/// Compact little-endian float32 BLOB encoder (1536 dims = 6 KB vs 92 KB JSON text).
pub fn encode_vector_f32(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

pub fn decode_vector_blob(bytes: &[u8]) -> Vec<f32> {
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return vec![];
    }
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

/// Reads BOTH new compact float32 BLOB rows AND legacy Python JSON TEXT rows seamlessly.
pub fn decode_vector_compat(val: ValueRef<'_>) -> Vec<f32> {
    match val {
        ValueRef::Blob(bytes) => decode_vector_blob(bytes),
        ValueRef::Text(bytes) => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                serde_json::from_str::<Vec<f32>>(s).unwrap_or_default()
            } else {
                vec![]
            }
        }
        _ => vec![],
    }
}

/// Cosine similarity returning None if either vector is empty OR dimensions do not match
/// (prevents silently truncating mismatched dimensions).
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return None;
    }
    let mut num = 0.0f64;
    let mut da = 0.0f64;
    let mut db = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = x as f64;
        let yf = y as f64;
        num += xf * yf;
        da += xf * xf;
        db += yf * yf;
    }
    if da == 0.0 || db == 0.0 {
        return Some(0.0);
    }
    Some(num / (da.sqrt() * db.sqrt()))
}
