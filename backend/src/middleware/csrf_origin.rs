use crate::config::Settings;
use crate::response::error;
use axum::body::Body;
use axum::http::header::{COOKIE, HOST, ORIGIN, REFERER};
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use std::collections::HashSet;
use url::Url;

/// CSRF Origin/Referer protection for cookie-authenticated mutating API calls.
/// FIX: `/api/auth/2fa` is NOT exempted; only `/api/auth/login` (which covers `/api/auth/login/2fa`)
/// and bootstrap/webhook/telemetry/health endpoints are exempted.
const EXEMPT_PREFIXES: &[&str] = &[
    "/api/auth/login",
    "/api/setup/",
    "/api/webhook",
    "/api/telemetry/",
    "/api/health/ping",
    "/api/health/ready",
];

pub fn check_csrf(req: &Request<Body>, settings: &Settings) -> Option<Response> {
    let method = req.method();
    if matches!(
        *method,
        Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
    ) {
        return None;
    }
    let path = req.uri().path();
    if !path.starts_with("/api/") {
        return None;
    }
    if EXEMPT_PREFIXES.iter().any(|p| path.starts_with(p)) {
        return None;
    }

    // Only enforce when session cookie is present.
    let has_cookie = req.headers().get_all(COOKIE).iter().any(|v| {
        v.to_str()
            .map(|s| {
                s.split(';')
                    .any(|p| p.trim().starts_with(&format!("{}=", settings.cookie_name)))
            })
            .unwrap_or(false)
    });
    if !has_cookie {
        return None;
    }

    let candidate = req
        .headers()
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            req.headers()
                .get(REFERER)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });

    let Some(candidate) = candidate else {
        // Clients that omit Origin/Referer (e.g., same-site curl/tests) are allowed.
        return None;
    };

    if !is_allowed_origin(candidate, req, settings) {
        return Some(error(
            StatusCode::FORBIDDEN,
            2001,
            "csrf_origin_rejected",
            None,
        ));
    }
    None
}

fn is_allowed_origin(candidate: &str, req: &Request<Body>, settings: &Settings) -> bool {
    let Ok(parsed) = Url::parse(candidate) else {
        return false;
    };
    let Some(host_str) = parsed.host_str() else {
        return false;
    };
    let host_lower = host_str.to_ascii_lowercase();
    let cand_netloc = match parsed.port() {
        Some(p) if p != 80 && p != 443 => format!("{host_lower}:{p}"),
        _ => host_lower.clone(),
    };

    let mut allowed = HashSet::new();
    if let Some(h) = req.headers().get(HOST).and_then(|v| v.to_str().ok()) {
        let h_lower = h.trim().to_ascii_lowercase();
        if !h_lower.is_empty() {
            allowed.insert(h_lower.clone());
            if let Some((bare, _)) = h_lower.split_once(':') {
                allowed.insert(bare.to_string());
            }
        }
    }
    if let Some(h) = req.uri().host() {
        allowed.insert(h.to_ascii_lowercase());
    }

    for raw in
        std::iter::once(settings.site_base_url.as_str()).chain(settings.cors_origins.split(','))
    {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        if let Ok(u) = Url::parse(&with_scheme) {
            if let Some(uh) = u.host_str() {
                let uhl = uh.to_ascii_lowercase();
                allowed.insert(uhl.clone());
                if let Some(p) = u.port() {
                    if p != 80 && p != 443 {
                        allowed.insert(format!("{uhl}:{p}"));
                    }
                }
            }
        }
    }

    let snapshot: Vec<String> = allowed.iter().cloned().collect();
    for item in snapshot {
        if item.starts_with("127.0.0.1") {
            allowed.insert(item.replacen("127.0.0.1", "localhost", 1));
        }
        if item.starts_with("localhost") {
            allowed.insert(item.replacen("localhost", "127.0.0.1", 1));
        }
    }

    allowed.contains(&cand_netloc) || allowed.contains(&host_lower)
}
