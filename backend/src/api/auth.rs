use crate::middleware::rate_limit::OptionalPeerIp;
use crate::models::{row_to_user, User};
use crate::response::{error, error_with_key, fail, success};
use crate::security::auth::{
    build_auth_cookie, build_clear_cookie, create_access_token, create_pre_auth_token,
    decode_pre_auth_token, get_optional_user, hash_password, is_system_initialized,
    should_use_secure_cookie, verify_password,
};
use crate::security::totp::{
    generate_recovery_codes, generate_totp_secret, otpauth_url, verify_totp,
};
use crate::state::AppState;
use crate::utils::{log_audit, utcnow_iso};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/login", post(login))
        .route("/login/2fa", post(login_2fa))
        .route("/logout", post(logout))
        .route("/change-password", post(change_password))
        .route("/2fa/status", get(twofa_status))
        .route("/2fa/setup", post(twofa_setup))
        .route("/2fa/confirm", post(twofa_confirm))
        .route("/2fa/disable", post(twofa_disable))
        .route("/status", get(auth_status))
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct TwoFactorLoginReq {
    pre_auth_token: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    recovery_code: String,
}

#[derive(Deserialize)]
struct ChangePasswordReq {
    old_password: String,
    new_password: String,
}

#[derive(Deserialize)]
struct TwoFactorSetupReq {
    #[serde(default)]
    password: String,
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
struct TwoFactorConfirmReq {
    code: String,
}

#[derive(Deserialize)]
struct TwoFactorDisableReq {
    password: String,
    #[serde(default)]
    code: String,
}

fn peer_ip_str(peer: OptionalPeerIp) -> Option<String> {
    peer.0.map(|ip| ip.to_string())
}

fn login_success_response(state: &AppState, user: &User, headers: &HeaderMap) -> Response {
    let sys_init = is_system_initialized(&state.pool);
    let Ok(token) = create_access_token(user.id, user.token_version, &state.settings) else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            "token_create_failed",
            None,
        );
    };
    let mut resp = success(json!({
        "is_logged_in": true,
        "is_initialized": sys_init,
        "system_initialized": sys_init,
        "username": user.username,
    }));
    let secure = should_use_secure_cookie(headers, &state.settings);
    let cookie = build_auth_cookie(&state.settings, &token, secure);
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(SET_COOKIE, hv);
    }
    resp
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(payload): Json<LoginReq>,
) -> Response {
    let ip = peer_ip_str(peer);
    if let Some(wait_secs) = state.account_lockout.check_locked(&payload.username) {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            4291,
            "account_temporarily_locked",
            Some(json!({"retry_after_seconds": wait_secs})),
        );
    }
    let user_opt: Option<User> = state.pool.get().ok().and_then(|c| {
        c.query_row(
            "SELECT * FROM users WHERE username = ?1",
            params![payload.username],
            row_to_user,
        )
        .optional()
        .ok()
        .flatten()
    });

    let Some(user) = user_opt else {
        state.account_lockout.record_failure(&payload.username);
        if let Ok(c) = state.pool.get() {
            log_audit(
                &c,
                "user",
                "auth.login_fail",
                Some("user"),
                Some(&payload.username),
                Some(json!({"reason": "user_not_found"})),
                ip.as_deref(),
                "warning",
            );
        }
        return fail("invalid_credentials");
    };

    if !verify_password(&payload.password, &user.password_hash) {
        state.account_lockout.record_failure(&payload.username);
        if let Ok(c) = state.pool.get() {
            log_audit(
                &c,
                "user",
                "auth.login_fail",
                Some("user"),
                Some(&user.id.to_string()),
                Some(json!({"reason": "bad_password"})),
                ip.as_deref(),
                "warning",
            );
        }
        return fail("invalid_credentials");
    }

    if user.totp_enabled {
        let Ok(pre_token) = create_pre_auth_token(user.id, user.token_version, &state.settings)
        else {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                5000,
                "token_create_failed",
                None,
            );
        };
        if let Ok(c) = state.pool.get() {
            log_audit(
                &c,
                "user",
                "auth.2fa.required",
                Some("user"),
                Some(&user.id.to_string()),
                None,
                ip.as_deref(),
                "info",
            );
        }
        return success(json!({
            "requires_2fa": true,
            "is_logged_in": false,
            "pre_auth_token": pre_token,
            "username": user.username,
        }));
    }

    state.account_lockout.reset(&payload.username);
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "auth.login",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            ip.as_deref(),
            "info",
        );
    }
    login_success_response(&state, &user, &headers)
}

async fn login_2fa(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(payload): Json<TwoFactorLoginReq>,
) -> Response {
    let ip = peer_ip_str(peer);
    let Ok((user_id, ver)) = decode_pre_auth_token(&payload.pre_auth_token, &state.settings) else {
        return fail("token_invalid");
    };
    let Some(user) = state.pool.get().ok().and_then(|c| {
        c.query_row(
            "SELECT * FROM users WHERE id = ?1",
            params![user_id],
            row_to_user,
        )
        .optional()
        .ok()
        .flatten()
    }) else {
        return fail("twofa_invalid");
    };
    if !user.totp_enabled || ver != user.token_version {
        return fail("twofa_invalid");
    }
    if let Some(wait_secs) = state.account_lockout.check_locked(&user.username) {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            4291,
            "account_temporarily_locked",
            Some(json!({"retry_after_seconds": wait_secs})),
        );
    }

    let mut verified = false;
    if !payload.code.trim().is_empty() {
        if let Some(ref enc) = user.totp_secret_enc {
            if let Ok(secret) = state.encryptor.decrypt(enc) {
                verified = verify_totp(&secret, &payload.code, 1);
            }
        }
    } else if !payload.recovery_code.trim().is_empty() {
        let hashes: Vec<String> = user
            .recovery_codes_hash
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();
        let mut remaining = Vec::new();
        for h in hashes {
            if !verified && verify_password(payload.recovery_code.trim(), &h) {
                verified = true;
                continue;
            }
            remaining.push(h);
        }
        if verified {
            if let Ok(c) = state.pool.get() {
                let _ = c.execute(
                    "UPDATE users SET recovery_codes_hash = ?2 WHERE id = ?1",
                    params![
                        user.id,
                        serde_json::to_string(&remaining).unwrap_or_default()
                    ],
                );
            }
        }
    }

    if !verified {
        state.account_lockout.record_failure(&user.username);
        if let Ok(c) = state.pool.get() {
            log_audit(
                &c,
                "user",
                "auth.2fa.login_fail",
                Some("user"),
                Some(&user.id.to_string()),
                None,
                ip.as_deref(),
                "warning",
            );
        }
        return fail("twofa_invalid");
    }

    state.account_lockout.reset(&user.username);
    if let Ok(c) = state.pool.get() {
        log_audit(
            &c,
            "user",
            "auth.2fa.login_ok",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            ip.as_deref(),
            "info",
        );
    }
    login_success_response(&state, &user, &headers)
}

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
) -> Response {
    let ip = peer_ip_str(peer);
    if let Some(user) = get_optional_user(&state.pool, &headers, &state.settings) {
        // FIX (P1-7): Bump token_version to revoke all previously issued JWTs!
        if let Ok(c) = state.pool.get() {
            let _ = c.execute(
                "UPDATE users SET token_version = token_version + 1 WHERE id = ?1",
                params![user.id],
            );
            log_audit(
                &c,
                "user",
                "auth.logout",
                Some("user"),
                Some(&user.id.to_string()),
                None,
                ip.as_deref(),
                "info",
            );
        }
    }
    let mut resp = success(json!({"logged_out": true}));
    let secure = should_use_secure_cookie(&headers, &state.settings);
    let cookie = build_clear_cookie(&state.settings, secure);
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(SET_COOKIE, hv);
    }
    resp
}

async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(payload): Json<ChangePasswordReq>,
) -> Response {
    let user = match state.require_user(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if payload.new_password.len() < 8 {
        return error(StatusCode::BAD_REQUEST, 1001, "密码长度至少 8 位", None);
    }
    if !verify_password(&payload.old_password, &user.password_hash) {
        return error_with_key(
            StatusCode::BAD_REQUEST,
            1001,
            "旧密码错误",
            "errors.raw.old_password_invalid",
            None,
        );
    }
    let Ok(new_hash) = hash_password(&payload.new_password) else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, 5000, "hash_failed", None);
    };
    let ip = peer_ip_str(peer);
    let new_ver = user.token_version + 1;
    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE users SET password_hash = ?2, is_initialized = 1, token_version = ?3 WHERE id = ?1",
            params![user.id, new_hash, new_ver],
        );
        log_audit(
            &c,
            "user",
            "auth.change_password",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            ip.as_deref(),
            "info",
        );
    }
    // Issue fresh cookie for current session while invalidating all old sessions.
    let mut resp = success(json!({"changed": true}));
    if let Ok(tok) = create_access_token(user.id, new_ver, &state.settings) {
        let secure = should_use_secure_cookie(&headers, &state.settings);
        if let Ok(hv) = HeaderValue::from_str(&build_auth_cookie(&state.settings, &tok, secure)) {
            resp.headers_mut().insert(SET_COOKIE, hv);
        }
    }
    resp
}

async fn twofa_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match state.require_user(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    success(json!({
        "enabled": user.totp_enabled,
        "confirmed": user.totp_confirmed_at.is_some(),
    }))
}

/// FIX (Security Bug #20):
/// - If 2FA is ALREADY enabled, require valid `password` + current TOTP `code` before re-keying!
/// - Store new secret in `totp_pending_secret_enc` instead of immediately disabling active 2FA!
async fn twofa_setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    body: Bytes,
) -> Response {
    let user = match state.require_user(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let req: TwoFactorSetupReq = if body.is_empty() {
        TwoFactorSetupReq {
            password: String::new(),
            code: String::new(),
        }
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                return error(StatusCode::BAD_REQUEST, 4001, "invalid_json_body", None);
            }
        }
    };
    if user.totp_enabled {
        if req.password.is_empty() || !verify_password(&req.password, &user.password_hash) {
            return error_with_key(
                StatusCode::BAD_REQUEST,
                1001,
                "密码错误",
                "errors.raw.password_invalid",
                None,
            );
        }
        let valid_code = user
            .totp_secret_enc
            .as_deref()
            .and_then(|enc| state.encryptor.decrypt(enc).ok())
            .map(|secret| verify_totp(&secret, &req.code, 1))
            .unwrap_or(false);
        if !valid_code {
            return fail("twofa_invalid");
        }
    }

    let secret = generate_totp_secret();
    let recovery_codes = generate_recovery_codes(10);
    let Ok(secret_enc) = state.encryptor.encrypt(&secret) else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            5000,
            "encrypt_failed",
            None,
        );
    };
    let hashed_codes: Vec<String> = recovery_codes
        .iter()
        .filter_map(|c| hash_password(c).ok())
        .collect();
    let ip = peer_ip_str(peer);

    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE users SET totp_pending_secret_enc = ?2, recovery_codes_hash = ?3 WHERE id = ?1",
            params![
                user.id,
                secret_enc,
                serde_json::to_string(&hashed_codes).unwrap_or_default()
            ],
        );
        log_audit(
            &c,
            "user",
            "auth.2fa.setup",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            ip.as_deref(),
            "info",
        );
    }

    success(json!({
        "otpauth_url": otpauth_url(&secret, &user.username, "Quanzhen Night Journal"),
        "secret": secret,
        "recovery_codes": recovery_codes,
    }))
}

async fn twofa_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(payload): Json<TwoFactorConfirmReq>,
) -> Response {
    let user = match state.require_user(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let ip = peer_ip_str(peer);
    // Prefer pending secret; fall back to legacy totp_secret_enc if unconfirmed.
    let pending_enc = user.totp_pending_secret_enc.as_deref().or({
        if !user.totp_enabled {
            user.totp_secret_enc.as_deref()
        } else {
            None
        }
    });
    let Some(enc) = pending_enc else {
        return fail("twofa_invalid");
    };
    let Ok(secret) = state.encryptor.decrypt(enc) else {
        return fail("twofa_invalid");
    };
    if !verify_totp(&secret, &payload.code, 1) {
        if let Ok(c) = state.pool.get() {
            log_audit(
                &c,
                "user",
                "auth.2fa.confirm_fail",
                Some("user"),
                Some(&user.id.to_string()),
                None,
                ip.as_deref(),
                "warning",
            );
        }
        return fail("twofa_invalid");
    }

    let now = utcnow_iso();
    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE users SET totp_enabled = 1, totp_secret_enc = ?2, totp_pending_secret_enc = NULL, totp_confirmed_at = ?3 WHERE id = ?1",
            params![user.id, enc, now],
        );
        log_audit(
            &c,
            "user",
            "auth.2fa.confirm",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            ip.as_deref(),
            "info",
        );
    }
    success(json!({"enabled": true, "confirmed": true}))
}

async fn twofa_disable(
    State(state): State<AppState>,
    headers: HeaderMap,
    peer: OptionalPeerIp,
    Json(payload): Json<TwoFactorDisableReq>,
) -> Response {
    let user = match state.require_user(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if !verify_password(&payload.password, &user.password_hash) {
        return error_with_key(
            StatusCode::BAD_REQUEST,
            1001,
            "密码错误",
            "errors.raw.password_invalid",
            None,
        );
    }
    if user.totp_enabled {
        let ok = user
            .totp_secret_enc
            .as_deref()
            .and_then(|enc| state.encryptor.decrypt(enc).ok())
            .map(|secret| verify_totp(&secret, &payload.code, 1))
            .unwrap_or(false);
        if !ok {
            return fail("twofa_invalid");
        }
    }
    let ip = peer_ip_str(peer);
    if let Ok(c) = state.pool.get() {
        let _ = c.execute(
            "UPDATE users SET totp_enabled = 0, totp_secret_enc = NULL, totp_pending_secret_enc = NULL, totp_confirmed_at = NULL, recovery_codes_hash = NULL WHERE id = ?1",
            params![user.id],
        );
        log_audit(
            &c,
            "user",
            "auth.2fa.disable",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            ip.as_deref(),
            "info",
        );
    }
    success(json!({"enabled": false, "confirmed": false}))
}

async fn auth_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = get_optional_user(&state.pool, &headers, &state.settings);
    let sys_init = is_system_initialized(&state.pool);
    success(json!({
        "is_logged_in": user.is_some(),
        "is_initialized": sys_init,
        "system_initialized": sys_init,
        "username": user.map(|u| u.username),
    }))
}
