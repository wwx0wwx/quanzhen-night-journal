use crate::config::Settings;
use crate::db::DbPool;
use crate::models::{row_to_user, User};
use anyhow::Result;
use axum::http::header::COOKIE;
use axum::http::HeaderMap;
use chrono::{Duration, Utc};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenClaims {
    pub sub: String,
    pub exp: usize,
    #[serde(rename = "type")]
    pub token_type: String,
    #[serde(default)]
    pub jti: String,
    #[serde(default = "default_token_version")]
    pub ver: i64,
}

fn default_token_version() -> i64 {
    1
}

pub fn hash_password(password: &str) -> Result<String> {
    Ok(bcrypt::hash(password, bcrypt::DEFAULT_COST)?)
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    bcrypt::verify(password, hash).unwrap_or(false)
}

pub fn create_access_token(
    user_id: i64,
    token_version: i64,
    settings: &Settings,
) -> Result<String> {
    let exp = (Utc::now() + Duration::hours(settings.jwt_expire_hours.max(1))).timestamp() as usize;
    let claims = TokenClaims {
        sub: user_id.to_string(),
        exp,
        token_type: "access".to_string(),
        jti: Uuid::new_v4().to_string(),
        ver: token_version,
    };
    Ok(encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(settings.jwt_secret.as_bytes()),
    )?)
}

pub fn create_pre_auth_token(
    user_id: i64,
    token_version: i64,
    settings: &Settings,
) -> Result<String> {
    let exp = (Utc::now() + Duration::minutes(5)).timestamp() as usize;
    let claims = TokenClaims {
        sub: user_id.to_string(),
        exp,
        token_type: "pre_auth".to_string(),
        jti: Uuid::new_v4().to_string(),
        ver: token_version,
    };
    Ok(encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(settings.jwt_secret.as_bytes()),
    )?)
}

pub fn decode_token(token: &str, settings: &Settings) -> Result<TokenClaims> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    let data = decode::<TokenClaims>(
        token,
        &DecodingKey::from_secret(settings.jwt_secret.as_bytes()),
        &validation,
    )?;
    Ok(data.claims)
}

pub fn decode_pre_auth_token(token: &str, settings: &Settings) -> Result<(i64, i64)> {
    let claims = decode_token(token, settings)?;
    if claims.token_type != "pre_auth" {
        anyhow::bail!("invalid_token_type");
    }
    let user_id: i64 = claims.sub.parse()?;
    Ok((user_id, claims.ver))
}

pub fn extract_cookie<'a>(headers: &'a HeaderMap, cookie_name: &str) -> Option<&'a str> {
    for value in headers.get_all(COOKIE) {
        if let Ok(raw) = value.to_str() {
            for part in raw.split(';') {
                let trimmed = part.trim();
                if let Some((k, v)) = trimmed.split_once('=') {
                    if k.trim() == cookie_name {
                        let val = v.trim();
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn get_optional_user(pool: &DbPool, headers: &HeaderMap, settings: &Settings) -> Option<User> {
    let token = extract_cookie(headers, &settings.cookie_name)?;
    let claims = decode_token(token, settings).ok()?;
    if claims.token_type != "access" {
        return None;
    }
    let user_id: i64 = claims.sub.parse().ok()?;
    let conn = pool.get().ok()?;
    let user = conn
        .query_row(
            "SELECT * FROM users WHERE id = ?1",
            params![user_id],
            row_to_user,
        )
        .optional()
        .ok()??;
    if claims.ver != user.token_version {
        return None;
    }
    Some(user)
}

pub fn is_system_initialized(pool: &DbPool) -> bool {
    let Ok(conn) = pool.get() else {
        return false;
    };
    conn.query_row(
        "SELECT value FROM system_config WHERE key = 'system.initialized'",
        [],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
    .as_deref()
        == Some("1")
}

pub fn should_use_secure_cookie(headers: &HeaderMap, settings: &Settings) -> bool {
    if let Some(proto) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    {
        let first = proto
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !first.is_empty() {
            return first == "https";
        }
    }
    if let Some(fwd) = headers.get("forwarded").and_then(|v| v.to_str().ok()) {
        let lower = fwd.to_ascii_lowercase();
        if lower.contains("proto=https") {
            return true;
        }
        if lower.contains("proto=http") {
            return false;
        }
    }
    settings
        .site_base_url
        .trim()
        .to_ascii_lowercase()
        .starts_with("https://")
}

pub fn build_auth_cookie(settings: &Settings, token: &str, secure: bool) -> String {
    let max_age = settings.jwt_expire_hours.max(1) * 3600;
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{}",
        settings.cookie_name, token, max_age, secure_attr
    )
}

pub fn build_clear_cookie(settings: &Settings, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        settings.cookie_name, secure_attr
    )
}

/// Per-username brute-force lockout tracker (password + 2FA attempts).
#[derive(Debug, Clone, Default)]
pub struct AccountLockout {
    inner: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl AccountLockout {
    const MAX_ATTEMPTS: usize = 5;
    const WINDOW: StdDuration = StdDuration::from_secs(600);

    pub fn new() -> Self {
        Self::default()
    }

    pub fn check_locked(&self, username: &str) -> Option<u64> {
        let key = username.trim().to_ascii_lowercase();
        let mut guard = self.inner.lock().ok()?;
        let queue = guard.get_mut(&key)?;
        let now = Instant::now();
        while let Some(&front) = queue.front() {
            if now.duration_since(front) > Self::WINDOW {
                queue.pop_front();
            } else {
                break;
            }
        }
        if queue.len() >= Self::MAX_ATTEMPTS {
            let oldest = *queue.front()?;
            let remaining = Self::WINDOW
                .saturating_sub(now.duration_since(oldest))
                .as_secs()
                .max(1);
            Some(remaining)
        } else {
            None
        }
    }

    pub fn record_failure(&self, username: &str) {
        let key = username.trim().to_ascii_lowercase();
        if let Ok(mut guard) = self.inner.lock() {
            let queue = guard.entry(key).or_default();
            let now = Instant::now();
            while let Some(&front) = queue.front() {
                if now.duration_since(front) > Self::WINDOW {
                    queue.pop_front();
                } else {
                    break;
                }
            }
            queue.push_back(now);
        }
    }

    pub fn reset(&self, username: &str) {
        let key = username.trim().to_ascii_lowercase();
        if let Ok(mut guard) = self.inner.lock() {
            guard.remove(&key);
        }
    }
}
