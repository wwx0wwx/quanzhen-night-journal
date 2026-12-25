use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha1::Sha1;
use subtle::ConstantTimeEq;

type HmacSha1 = Hmac<Sha1>;

pub fn generate_totp_secret() -> String {
    let mut bytes = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut bytes);
    BASE32_NOPAD.encode(&bytes)
}

pub fn generate_recovery_codes(count: usize) -> Vec<String> {
    let mut rng = rand::thread_rng();
    (0..count)
        .map(|_| {
            let mut a = [0u8; 4];
            let mut b = [0u8; 4];
            rng.fill_bytes(&mut a);
            rng.fill_bytes(&mut b);
            format!("{}-{}", hex::encode(a), hex::encode(b))
        })
        .collect()
}

pub fn otpauth_url(secret: &str, username: &str, issuer: &str) -> String {
    let label = format!("{issuer}:{username}");
    let encoded_label = urlencoding(&label);
    let encoded_issuer = urlencoding(issuer);
    format!(
        "otpauth://totp/{encoded_label}?secret={secret}&issuer={encoded_issuer}&algorithm=SHA1&digits=6&period=30"
    )
}

fn urlencoding(input: &str) -> String {
    url::form_urlencoded::byte_serialize(input.as_bytes()).collect()
}

pub fn totp_code(secret: &str, for_time: i64, step: i64) -> Option<String> {
    let counter = (for_time / step) as u64;
    let key = BASE32_NOPAD
        .decode(
            secret
                .trim()
                .trim_end_matches('=')
                .to_ascii_uppercase()
                .as_bytes(),
        )
        .ok()?;
    let mut mac = HmacSha1::new_from_slice(&key).ok()?;
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = (digest[19] & 0x0f) as usize;
    let code_int = (((digest[offset] & 0x7f) as u32) << 24)
        | ((digest[offset + 1] as u32) << 16)
        | ((digest[offset + 2] as u32) << 8)
        | (digest[offset + 3] as u32);
    Some(format!("{:06}", code_int % 1_000_000))
}

pub fn verify_totp(secret: &str, code: &str, valid_window: i64) -> bool {
    let normalized: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if normalized.len() != 6 {
        return false;
    }
    let now = chrono::Utc::now().timestamp();
    for offset in -valid_window..=valid_window {
        if let Some(expected) = totp_code(secret, now + offset * 30, 30) {
            if bool::from(expected.as_bytes().ct_eq(normalized.as_bytes())) {
                return true;
            }
        }
    }
    false
}
