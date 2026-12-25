use crate::middleware::rate_limit::{resolve_client_ip, OptionalPeerIp};
use crate::response::success;
use crate::state::AppState;
use crate::utils::{sanitize_plain_text, utcnow_iso};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use rusqlite::params;
use serde::Deserialize;
use serde_json::json;
use std::net::IpAddr;

pub fn router() -> Router<AppState> {
    Router::new().route("/page-view", post(record_page_view))
}

#[derive(Deserialize)]
struct PageViewReq {
    path: String,
    #[serde(default, alias = "page_title")]
    title: String,
    #[serde(default)]
    referrer: String,
    #[serde(default)]
    #[allow(dead_code)]
    session_id: String,
}

const BOT_MARKERS: &[&str] = &[
    "googlebot",
    "googleother",
    "bingbot",
    "baiduspider",
    "yandexbot",
    "duckduckbot",
    "slurp",
    "bytespider",
    "petalbot",
    "semrushbot",
    "ahrefsbot",
    "mj12bot",
    "dotbot",
    "applebot",
    "facebookexternalhit",
    "twitterbot",
    "linkedinbot",
    "slackbot",
    "discordbot",
    "telegrambot",
    "headlesschrome",
    "phantomjs",
    "playwright",
    "puppeteer",
    "selenium",
    "curl/",
    "wget/",
    "python-requests",
    "python-urllib",
    "python/",
    "go-http-client",
    "okhttp/",
    "scrapy",
    "uptime",
    "pingdom",
    "statuscake",
    "crawler",
    "spider",
];

pub fn is_bot_user_agent(ua: &str) -> bool {
    let lower = ua.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    BOT_MARKERS.iter().any(|m| lower.contains(m))
}

pub fn anonymize_ip(ip_str: &str) -> String {
    match ip_str.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            let o = v4.octets();
            format!("{}.{}.{}.0", o[0], o[1], o[2])
        }
        Ok(IpAddr::V6(v6)) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::", s[0], s[1], s[2], s[3])
        }
        Err(_) => String::new(),
    }
}

async fn record_page_view(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(req): Json<PageViewReq>,
) -> Response {
    let ua = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if is_bot_user_agent(ua) {
        return success(json!({"recorded": false, "filtered": "bot"}));
    }

    let path = sanitize_plain_text(&req.path, 512);
    if path.is_empty() || path.starts_with("/admin") || path.starts_with("/api") {
        return success(json!({"recorded": false, "filtered": "path"}));
    }

    let raw_ip = resolve_client_ip(&headers, peer.0, &state.settings).unwrap_or_default();
    let anon_ip = anonymize_ip(&raw_ip);
    let page_title = sanitize_plain_text(&req.title, 256);
    let referrer = sanitize_plain_text(&req.referrer, 512);
    let ua_clean = sanitize_plain_text(ua, 512);
    let now = utcnow_iso();

    if let Ok(conn) = state.pool.get() {
        let _ = conn.execute(
            "INSERT INTO public_page_views (path, page_title, referrer, ip_address, user_agent, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![path, page_title, referrer, anon_ip, ua_clean, now],
        );
    }

    success(json!({"recorded": true}))
}
