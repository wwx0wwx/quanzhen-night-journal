use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub fn verify_bearer(auth_header: Option<&str>, token: &str) -> bool {
    let expected = token.trim();
    if expected.is_empty() {
        return false;
    }
    let Some(header) = auth_header else {
        return false;
    };
    let lower = header.to_ascii_lowercase();
    if !lower.starts_with("bearer ") {
        return false;
    }
    let provided = header[7..].trim();
    if provided.is_empty() {
        return false;
    }
    bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

pub fn verify_hmac(
    signature_header: Option<&str>,
    body: &[u8],
    secret: &str,
    timestamp_header: Option<&str>,
    max_skew_seconds: i64,
) -> bool {
    if secret.trim().is_empty() {
        return false;
    }
    let Some(sig_raw) = signature_header else {
        return false;
    };
    let mut signed_buf = Vec::with_capacity(body.len() + 32);
    if let Some(ts_str) = timestamp_header.map(str::trim).filter(|s| !s.is_empty()) {
        let Ok(ts) = ts_str.parse::<i64>() else {
            return false;
        };
        let now = chrono::Utc::now().timestamp();
        if (now - ts).abs() > max_skew_seconds {
            return false;
        }
        signed_buf.extend_from_slice(format!("{ts}.").as_bytes());
    }
    signed_buf.extend_from_slice(body);

    let trimmed = sig_raw.trim();
    let provided = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("sha256=") {
        trimmed[7..].trim()
    } else {
        trimmed
    };

    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(&signed_buf);
    let expected_hex = hex::encode(mac.finalize().into_bytes());
    bool::from(
        provided
            .to_ascii_lowercase()
            .as_bytes()
            .ct_eq(expected_hex.as_bytes()),
    )
}
