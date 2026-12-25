use crate::config::Settings;
use crate::response::error;
use axum::body::Body;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, Method, Request, StatusCode};
use axum::response::Response;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct RateLimitRule {
    pub bucket: &'static str,
    pub limit: usize,
    pub window: Duration,
}

const RULES: &[(&str, RateLimitRule)] = &[
    (
        "/api/auth/login/2fa",
        RateLimitRule {
            bucket: "/api/auth/login/2fa",
            limit: 10,
            window: Duration::from_secs(300),
        },
    ),
    (
        "/api/auth/login",
        RateLimitRule {
            bucket: "/api/auth/login",
            limit: 10,
            window: Duration::from_secs(300),
        },
    ),
    (
        "/api/setup/complete",
        RateLimitRule {
            bucket: "/api/setup/complete",
            limit: 5,
            window: Duration::from_secs(3600),
        },
    ),
    (
        "/api/webhook",
        RateLimitRule {
            bucket: "/api/webhook",
            limit: 30,
            window: Duration::from_secs(60),
        },
    ),
    (
        "/api/telemetry",
        RateLimitRule {
            bucket: "/api/telemetry",
            limit: 60,
            window: Duration::from_secs(60),
        },
    ),
    (
        "/api/config/test-llm",
        RateLimitRule {
            bucket: "/api/config/test-llm",
            limit: 20,
            window: Duration::from_secs(60),
        },
    ),
    (
        "/api/config/test-embedding",
        RateLimitRule {
            bucket: "/api/config/test-embedding",
            limit: 20,
            window: Duration::from_secs(60),
        },
    ),
];

const DEFAULT_RULE: RateLimitRule = RateLimitRule {
    bucket: "/api",
    limit: 240,
    window: Duration::from_secs(60),
};

struct LimiterState {
    events: HashMap<(&'static str, String), VecDeque<Instant>>,
    last_cleanup: Instant,
}

#[derive(Clone)]
pub struct RateLimiter {
    state: Arc<Mutex<LimiterState>>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(LimiterState {
                events: HashMap::new(),
                last_cleanup: Instant::now(),
            })),
        }
    }

    pub fn check(&self, key: &str, rule: RateLimitRule) -> (bool, u64) {
        let now = Instant::now();
        let Ok(mut guard) = self.state.lock() else {
            return (true, 0);
        };
        if now.duration_since(guard.last_cleanup) > Duration::from_secs(300) {
            guard.events.retain(|_, q| {
                q.back()
                    .map(|last| now.duration_since(*last) < Duration::from_secs(600))
                    .unwrap_or(false)
            });
            guard.last_cleanup = now;
        }
        let window = guard
            .events
            .entry((rule.bucket, key.to_string()))
            .or_default();
        while let Some(&front) = window.front() {
            if now.duration_since(front) >= rule.window {
                window.pop_front();
            } else {
                break;
            }
        }
        if window.len() >= rule.limit {
            let retry_after = window
                .front()
                .map(|&f| {
                    rule.window
                        .saturating_sub(now.duration_since(f))
                        .as_secs()
                        .max(1)
                })
                .unwrap_or(1);
            return (false, retry_after);
        }
        window.push_back(now);
        (true, 0)
    }

    pub fn check_request(
        &self,
        req: &Request<Body>,
        peer_ip: Option<IpAddr>,
        settings: &Settings,
    ) -> Option<Response> {
        if *req.method() == Method::OPTIONS {
            return None;
        }
        let path = req.uri().path();
        if !path.starts_with("/api/") || path == "/api/health/ping" || path == "/api/health/ready" {
            return None;
        }
        let client_key = resolve_client_ip(req.headers(), peer_ip, settings)
            .unwrap_or_else(|| "unknown".to_string());
        let rule = resolve_rule(path);
        let (allowed, retry_after) = self.check(&client_key, rule);
        if allowed {
            return None;
        }
        let mut resp = error(
            StatusCode::TOO_MANY_REQUESTS,
            4291,
            "rate_limit_exceeded",
            Some(json!({
                "bucket": rule.bucket,
                "retry_after_seconds": retry_after,
            })),
        );
        if let Ok(hv) = HeaderValue::from_str(&retry_after.to_string()) {
            resp.headers_mut().insert(RETRY_AFTER, hv);
        }
        Some(resp)
    }
}

pub fn resolve_rule(path: &str) -> RateLimitRule {
    for (prefix, rule) in RULES {
        if path.starts_with(prefix) {
            return *rule;
        }
    }
    DEFAULT_RULE
}

/// Infallible extractor for the peer IP when `into_make_service_with_connect_info` is active.
/// Returns `None` in unit/integration tests using `oneshot()` without `ConnectInfo`.
pub struct OptionalPeerIp(pub Option<IpAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for OptionalPeerIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0.ip());
        Ok(OptionalPeerIp(ip))
    }
}

/// Extract real client IP only when peer IP belongs to trusted proxy CIDRs (e.g., Caddy container
/// network, loopback, or Cloudflare). Prevents both spoofed headers and shared-bucket collapse.
pub fn resolve_client_ip(
    headers: &axum::http::HeaderMap,
    peer_ip: Option<IpAddr>,
    settings: &Settings,
) -> Option<String> {
    let is_trusted = peer_ip
        .map(|ip| settings.is_trusted_proxy_ip(ip))
        .unwrap_or(false);
    if is_trusted {
        for hdr in ["cf-connecting-ip", "x-real-ip", "x-forwarded-for"] {
            if let Some(raw) = headers.get(hdr).and_then(|v| v.to_str().ok()) {
                let first = raw.split(',').next().unwrap_or("").trim();
                if !first.is_empty() && first.parse::<IpAddr>().is_ok() {
                    return Some(first.to_string());
                }
            }
        }
    }
    peer_ip.map(|ip| ip.to_string())
}
