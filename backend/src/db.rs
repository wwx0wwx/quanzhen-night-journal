use crate::config::Settings;
use anyhow::{Context, Result};
use r2d2::{CustomizeConnection, Pool};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::Connection;
use std::fs;
use tracing::info;

pub type DbPool = Pool<SqliteConnectionManager>;
pub type DbConn = r2d2::PooledConnection<SqliteConnectionManager>;

#[derive(Debug)]
struct SqlitePragmaCustomizer;

impl CustomizeConnection<Connection, rusqlite::Error> for SqlitePragmaCustomizer {
    fn on_acquire(&self, conn: &mut Connection) -> std::result::Result<(), rusqlite::Error> {
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;
             PRAGMA journal_mode=WAL;",
        )?;
        Ok(())
    }
}

pub fn create_pool(settings: &Settings) -> Result<DbPool> {
    let db_path = settings.database_path();
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create db dir {}", parent.display()))?;
    }
    let manager = SqliteConnectionManager::file(&db_path);
    let pool = Pool::builder()
        .max_size(12)
        .connection_customizer(Box::new(SqlitePragmaCustomizer))
        .build(manager)
        .with_context(|| format!("failed to create sqlite pool for {}", db_path.display()))?;
    Ok(pool)
}

pub fn init_database(pool: &DbPool, settings: &Settings) -> Result<()> {
    fs::create_dir_all(&settings.data_dir)?;
    fs::create_dir_all(settings.hugo_post_dir())?;
    fs::create_dir_all(&settings.hugo_public_dir)?;
    fs::create_dir_all(&settings.ghost_dir)?;
    fs::create_dir_all(settings.backup_dir())?;
    if let Some(p) = settings.build_signal_file.parent() {
        fs::create_dir_all(p)?;
    }
    if let Some(p) = settings.build_status_file.parent() {
        fs::create_dir_all(p)?;
    }

    let conn = pool.get()?;
    conn.execute_batch("PRAGMA encoding = 'UTF-8';")?;

    let default_hash = bcrypt::hash("quanzhen", bcrypt::DEFAULT_COST)
        .context("failed to hash default admin password")?;

    let schema_sql = fs::read_to_string(&settings.schema_file)
        .with_context(|| format!("failed to read schema {}", settings.schema_file.display()))?
        .replace("$PLACEHOLDER_HASH$", &default_hash);

    conn.execute_batch(&schema_sql)
        .context("failed to apply database_schema.sql")?;

    // Ensure additive tables exist for upgrades from older schemas.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS memory_vectors (
            memory_id INTEGER PRIMARY KEY,
            embedding TEXT NOT NULL DEFAULT '[]'
        );
        CREATE TABLE IF NOT EXISTS post_vectors (
            post_id INTEGER PRIMARY KEY,
            embedding TEXT NOT NULL DEFAULT '[]'
        );
        CREATE TABLE IF NOT EXISTS audit_event_definitions (
            action TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            target_label TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS public_page_views (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT NOT NULL DEFAULT '/',
            page_title TEXT NOT NULL DEFAULT '',
            referrer TEXT NOT NULL DEFAULT '',
            ip_address TEXT NOT NULL DEFAULT '',
            user_agent TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX IF NOT EXISTS idx_public_page_views_created
            ON public_page_views (created_at);
        CREATE INDEX IF NOT EXISTS idx_public_page_views_path_created
            ON public_page_views (path, created_at);
        CREATE TABLE IF NOT EXISTS world_outposts (
            node_id INTEGER PRIMARY KEY,
            raw_name TEXT NOT NULL DEFAULT '',
            country TEXT NOT NULL DEFAULT '',
            node_group TEXT NOT NULL DEFAULT 'OUT',
            circuit TEXT NOT NULL DEFAULT '',
            codename TEXT NOT NULL DEFAULT '',
            keeper_note TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'online',
            first_seen_at TEXT NOT NULL,
            last_seen_at TEXT NOT NULL,
            last_online_at TEXT,
            last_uptime_secs INTEGER NOT NULL DEFAULT 0,
            last_expires_in INTEGER,
            miss_count INTEGER NOT NULL DEFAULT 0,
            last_event_at TEXT
        );
        CREATE TABLE IF NOT EXISTS world_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source TEXT NOT NULL DEFAULT 'outpost',
            event_kind TEXT NOT NULL DEFAULT '',
            circuit TEXT NOT NULL DEFAULT '',
            outpost_node_id INTEGER,
            codename TEXT NOT NULL DEFAULT '',
            wuxia_signal TEXT NOT NULL,
            severity INTEGER NOT NULL DEFAULT 1,
            consumed_post_id INTEGER,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_world_events_unconsumed
            ON world_events (consumed_post_id, severity DESC, created_at DESC);
        CREATE TABLE IF NOT EXISTS memory_facts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            persona_id INTEGER NOT NULL,
            source_post_id INTEGER NOT NULL,
            source_post_title TEXT NOT NULL DEFAULT '',
            subject TEXT NOT NULL,
            claim TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'active',
            superseded_by_post INTEGER,
            superseded_note TEXT,
            marginalia_written INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            superseded_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_memory_facts_persona_status
            ON memory_facts (persona_id, status, created_at DESC);
        CREATE TABLE IF NOT EXISTS post_marginalia (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            target_post_id INTEGER NOT NULL,
            from_post_id INTEGER NOT NULL,
            from_post_title TEXT NOT NULL DEFAULT '',
            inscribed_date TEXT NOT NULL,
            note TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_post_marginalia_target
            ON post_marginalia (target_post_id, id ASC);",
    )?;

    ensure_column(
        &conn,
        "generation_tasks",
        "queue_wait_ms",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(
        &conn,
        "generation_tasks",
        "trace_json",
        "TEXT NOT NULL DEFAULT '[]'",
    )?;
    ensure_column(&conn, "generation_tasks", "error_code", "TEXT")?;
    ensure_column(&conn, "generation_tasks", "acknowledged_at", "TEXT")?;

    ensure_column(&conn, "users", "totp_enabled", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(&conn, "users", "totp_secret_enc", "TEXT")?;
    ensure_column(&conn, "users", "totp_pending_secret_enc", "TEXT")?;
    ensure_column(&conn, "users", "totp_confirmed_at", "TEXT")?;
    ensure_column(&conn, "users", "recovery_codes_hash", "TEXT")?;
    ensure_column(
        &conn,
        "users",
        "token_version",
        "INTEGER NOT NULL DEFAULT 1",
    )?;

    ensure_column(&conn, "sensory_snapshots", "io_read_delta_bytes", "INTEGER")?;
    ensure_column(
        &conn,
        "sensory_snapshots",
        "io_write_delta_bytes",
        "INTEGER",
    )?;
    ensure_column(&conn, "sensory_snapshots", "io_read_bytes_per_sec", "REAL")?;
    ensure_column(&conn, "sensory_snapshots", "io_write_bytes_per_sec", "REAL")?;
    ensure_column(
        &conn,
        "sensory_snapshots",
        "network_rx_delta_bytes",
        "INTEGER",
    )?;
    ensure_column(
        &conn,
        "sensory_snapshots",
        "network_tx_delta_bytes",
        "INTEGER",
    )?;
    ensure_column(
        &conn,
        "sensory_snapshots",
        "network_rx_bytes_per_sec",
        "REAL",
    )?;
    ensure_column(
        &conn,
        "sensory_snapshots",
        "network_tx_bytes_per_sec",
        "REAL",
    )?;
    ensure_column(
        &conn,
        "sensory_snapshots",
        "sample_interval_seconds",
        "REAL",
    )?;
    ensure_column(&conn, "cost_records", "stage", "TEXT NOT NULL DEFAULT ''")?;

    // Deduplicate any historical duplicate webhook dedup_keys before adding unique index.
    let _ = conn.execute(
        "DELETE FROM events
         WHERE event_type = 'webhook'
           AND auth_status = 'passed'
           AND dedup_key IS NOT NULL
           AND id NOT IN (
               SELECT MIN(id) FROM events
               WHERE event_type = 'webhook' AND auth_status = 'passed' AND dedup_key IS NOT NULL
               GROUP BY dedup_key
           )",
        [],
    );
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_events_webhook_dedup_unique
         ON events (dedup_key)
         WHERE event_type = 'webhook' AND auth_status = 'passed' AND dedup_key IS NOT NULL;",
    )?;

    // Intentionally DO NOT run legacy _normalize_article_memories() which stripped narrative metadata on boot.
    info!(
        "database initialized at {}",
        settings.database_path().display()
    );
    Ok(())
}

fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: Vec<String> = stmt
        .query_map([], |row| row.get(1))?
        .filter_map(|r| r.ok())
        .collect();
    if existing.iter().any(|c| c == column) {
        return Ok(());
    }
    conn.execute(
        &format!("ALTER TABLE {table} ADD COLUMN {column} {ddl}"),
        [],
    )?;
    Ok(())
}
