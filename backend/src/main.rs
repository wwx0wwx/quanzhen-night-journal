use anyhow::Result;
use chrono::Duration;
use quanzhen_core::build_router;
use quanzhen_core::config::Settings;
use quanzhen_core::db::{create_pool, init_database};
use quanzhen_core::models::row_to_event;
use quanzhen_core::security::encryption::ensure_encryptor;
use quanzhen_core::state::AppState;
use quanzhen_core::utils::{create_seed_posts, ensure_audit_event_definitions, utcnow};
use rusqlite::{params, OptionalExtension};
use std::net::SocketAddr;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,quanzhen_core=info,tower_http=info")),
        )
        .init();

    let settings = Settings::from_env();
    settings.validate_runtime()?;

    let pool = create_pool(&settings)?;
    init_database(&pool, &settings)?;

    let (encryptor, cleared_legacy_key) = ensure_encryptor(&pool, &settings)?;
    if cleared_legacy_key {
        info!("Cleared legacy plaintext system.encryption_key from database");
    }

    ensure_audit_event_definitions(&pool)?;

    let state = AppState::build(settings.clone(), pool.clone(), encryptor);

    let seed_persona_id = state.persona_engine.ensure_seed_persona(&settings)?;
    if let Ok(created) = create_seed_posts(&pool, &settings, seed_persona_id) {
        if created > 0 {
            info!(created, "Created seed posts");
        }
    }

    if let Ok(purged) = state.config.purge_deprecated_keys() {
        if !purged.is_empty() {
            info!(?purged, "Purged deprecated system_config keys");
        }
    }

    let decrypt_errors = state.config.get_decrypt_error_keys();
    if !decrypt_errors.is_empty() {
        warn!(
            keys = ?decrypt_errors,
            fingerprint = %state.encryptor.key_fingerprint(),
            "Some encrypted config values failed to decrypt with active ENCRYPTION_KEY"
        );
    }

    match state.site_runtime.apply().await {
        Ok(res) => info!(?res, "Applied site runtime configuration"),
        Err(e) => warn!(error = %e, "Site runtime apply reported an error during startup"),
    }

    if let Ok(summary) = state.orchestrator.recover_interrupted_tasks() {
        info!(%summary, "Recovered interrupted tasks on startup");
        if let Some(ids) = summary.get("requeued_event_ids").and_then(|v| v.as_array()) {
            for ev_val in ids {
                if let Some(ev_id) = ev_val.as_i64() {
                    let event = pool.get().ok().and_then(|c| {
                        c.query_row(
                            "SELECT * FROM events WHERE id = ?1",
                            params![ev_id],
                            row_to_event,
                        )
                        .optional()
                        .ok()
                        .flatten()
                    });
                    if let Some(ev) = event {
                        let orch = state.orchestrator.clone();
                        tokio::spawn(async move {
                            let _ = orch.execute(&ev, None).await;
                        });
                    }
                }
            }
        }
    }

    // Prune public_page_views older than 90 days on startup.
    let cutoff = (utcnow() - Duration::days(90)).to_rfc3339();
    if let Ok(conn) = pool.get() {
        let _ = conn.execute(
            "DELETE FROM public_page_views WHERE created_at < ?1",
            params![cutoff],
        );
    }

    state
        .folder_monitor
        .start(tokio::runtime::Handle::current());
    state.scheduler.start();

    let app = build_router(state.clone());
    let addr: SocketAddr = format!("{}:{}", settings.bind_addr, settings.port)
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 8000)));
    info!(%addr, version = env!("CARGO_PKG_VERSION"), "Quanzhen Night Journal Rust core listening");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    state.scheduler.stop();
    state.folder_monitor.stop();
    info!("Quanzhen Night Journal core shut down cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
