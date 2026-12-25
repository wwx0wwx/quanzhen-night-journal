use crate::config::Settings;
use crate::db::DbPool;
use crate::utils::utcnow_iso;
use anyhow::{anyhow, bail, Context, Result};
use fernet::Fernet;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tracing::{info, warn};

pub const LEGACY_DB_KEY: &str = "system.encryption_key";

#[derive(Clone)]
pub struct ConfigEncryptor {
    key_str: String,
    source: String,
}

impl ConfigEncryptor {
    pub fn from_key(key: &str, source: &str) -> Result<Self> {
        let normalized = normalize_key(key);
        Fernet::new(&normalized).ok_or_else(|| anyhow!("invalid Fernet encryption key"))?;
        Ok(Self {
            key_str: normalized,
            source: source.to_string(),
        })
    }

    pub fn generate_key() -> String {
        Fernet::generate_key()
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn key_fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.key_str.as_bytes());
        hex::encode(hasher.finalize())[..16].to_string()
    }

    pub fn encrypt(&self, plaintext: &str) -> Result<String> {
        let fernet = Fernet::new(&self.key_str).ok_or_else(|| anyhow!("invalid fernet key"))?;
        Ok(fernet.encrypt(plaintext.as_bytes()))
    }

    pub fn decrypt(&self, token: &str) -> Result<String> {
        let fernet = Fernet::new(&self.key_str).ok_or_else(|| anyhow!("invalid fernet key"))?;
        let bytes = fernet
            .decrypt(token)
            .map_err(|_| anyhow!("invalid_encrypted_value"))?;
        String::from_utf8(bytes).map_err(|_| anyhow!("invalid_encrypted_utf8"))
    }
}

fn normalize_key(raw: &str) -> String {
    raw.trim().trim_matches('"').trim_matches('\'').to_string()
}

fn read_key_file(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let norm = normalize_key(&raw);
    if norm.is_empty() {
        None
    } else {
        Some(norm)
    }
}

fn write_key_file(path: &Path, key: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, format!("{key}\n"))
        .with_context(|| format!("failed to write encryption key file {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("failed to chmod 0600 {}", path.display()))?;
    Ok(())
}

/// Resolve Fernet master key.
///
/// Security guarantees:
/// 1. Priority: ENCRYPTION_KEY env -> data/.encryption_key (0600) -> legacy system.encryption_key (migrated out).
/// 2. ALWAYS clears legacy plaintext system.encryption_key in DB even when ENCRYPTION_KEY env is set.
/// 3. NEVER falls back to storing a generated master key in SQLite; fails fast if key file is unwritable.
pub fn ensure_encryptor(pool: &DbPool, settings: &Settings) -> Result<(ConfigEncryptor, bool)> {
    let conn = pool.get()?;
    let key_file = settings.key_file_path();
    let legacy_val: Option<String> = conn
        .query_row(
            "SELECT value FROM system_config WHERE key = ?1",
            params![LEGACY_DB_KEY],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .map(|s| normalize_key(&s))
        .filter(|s| !s.is_empty());

    let mut created = false;
    let mut source = String::new();
    let mut resolved = normalize_key(&settings.encryption_key);
    if !resolved.is_empty() {
        source = "env".to_string();
    }

    if resolved.is_empty() {
        if let Some(file_key) = read_key_file(&key_file) {
            resolved = file_key;
            source = "file".to_string();
        }
    }

    if resolved.is_empty() {
        if let Some(ref db_key) = legacy_val {
            // Migrate out of DB to key file (fail fast if file cannot be written).
            write_key_file(&key_file, db_key)?;
            resolved = db_key.clone();
            source = "file_migrated".to_string();
            warn!(
                "migrated legacy encryption key from system_config to {}; consider setting ENCRYPTION_KEY env",
                key_file.display()
            );
        }
    }

    if resolved.is_empty() {
        let new_key = ConfigEncryptor::generate_key();
        // Fail fast — NEVER write generated master key back into SQLite!
        write_key_file(&key_file, &new_key).map_err(|err| {
            anyhow!(
                "cannot persist encryption key to {} and ENCRYPTION_KEY env is unset: {err}",
                key_file.display()
            )
        })?;
        resolved = new_key;
        source = "generated_file".to_string();
        created = true;
    }

    let encryptor = ConfigEncryptor::from_key(&resolved, &source)?;

    // Always clear plaintext legacy key from DB once active key is resolved (including env mode).
    let mut cleared_legacy = false;
    if let Some(ref db_key) = legacy_val {
        if db_key != &resolved {
            warn!(
                "legacy system.encryption_key differs from active {} key; clearing DB copy anyway (ensure secrets can be decrypted)",
                source
            );
        }
        let now = utcnow_iso();
        conn.execute(
            "UPDATE system_config SET value = '', updated_at = ?2 WHERE key = ?1",
            params![LEGACY_DB_KEY, now],
        )?;
        cleared_legacy = true;
        info!("cleared plaintext legacy system.encryption_key from database");
    }

    if created && settings.is_production() && source == "generated_file" {
        info!(
            "generated new encryption key file at {} (0600)",
            key_file.display()
        );
    }

    // Quick sanity validation: if we got here without error, key is valid Fernet.
    let _ = bail_if_empty(&resolved)?;
    Ok((encryptor, cleared_legacy))
}

fn bail_if_empty(s: &str) -> Result<&str> {
    if s.is_empty() {
        bail!("encryption key is empty");
    }
    Ok(s)
}
