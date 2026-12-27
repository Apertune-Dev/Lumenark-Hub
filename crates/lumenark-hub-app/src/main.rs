//! Lumenark Hub server binary: configuration and wiring (M1 design §9,
//! M2 design §9). Binds to localhost by default; TLS termination via
//! reverse proxy is documented with M6 packaging.

use lumenark_hub_api::{AppState, router};
use lumenark_hub_db as db;
use lumenark_hub_storage::{FilesystemStore, RenditionStore};
use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
enum StartupError {
    #[error("HUB_DATABASE_URL is required (postgres://user:pass@host:5432/dbname)")]
    MissingDatabaseUrl,
    #[error("HUB_BIND_ADDR must be a socket address like 127.0.0.1:8080")]
    InvalidBindAddr,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[tokio::main]
async fn main() -> Result<(), StartupError> {
    run().await
}

/// Graceful shutdown on SIGINT (Ctrl+C) and SIGTERM (unix: containers,
/// systemd). A process running as container PID 1 only receives signals it
/// has a handler for — without this, `podman stop` would wait out the
/// timeout and SIGKILL (observed during M6 slice 4 verification).
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            eprintln!("lumenark-hub: ctrl_c handler error: {err}");
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => eprintln!("lumenark-hub: SIGTERM handler error: {err}"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    eprintln!("lumenark-hub: shutdown signal received, draining in-flight requests");
}

async fn run() -> Result<(), StartupError> {
    let database_url =
        std::env::var("HUB_DATABASE_URL").map_err(|_| StartupError::MissingDatabaseUrl)?;
    let bind: SocketAddr = std::env::var("HUB_BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8080".to_string())
        .parse()
        .map_err(|_| StartupError::InvalidBindAddr)?;
    let rate_limit_per_minute: u32 = std::env::var("HUB_RATE_LIMIT_PER_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    // Per-key rate limit for authenticated requests (desktop-client-support
    // slice 1, design §H2).
    let key_rate_limit_per_minute: u32 = std::env::var("HUB_KEY_RATE_LIMIT_PER_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(lumenark_hub_api::DEFAULT_KEY_RATE_LIMIT_PER_MIN);
    // Maximum change-push body size (desktop-client-support slice 1,
    // design §H4).
    let max_push_bytes: usize = std::env::var("HUB_MAX_PUSH_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(lumenark_hub_api::DEFAULT_MAX_PUSH_BYTES);
    let data_dir = std::env::var("HUB_DATA_DIR").unwrap_or_else(|_| "./var".to_string());
    let max_rendition_bytes: usize = std::env::var("HUB_MAX_RENDITION_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10 * 1024 * 1024);
    let gallery_page_size: usize = std::env::var("HUB_GALLERY_PAGE_SIZE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    let max_file_relay_bytes: usize = std::env::var("HUB_MAX_FILE_RELAY_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(lumenark_hub_api::DEFAULT_MAX_FILE_RELAY_BYTES);
    let file_request_ttl_seconds: i64 = std::env::var("HUB_FILE_REQUEST_TTL_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(lumenark_hub_api::DEFAULT_FILE_REQUEST_TTL_SECONDS);
    // TLS peer enforcement (M6 slice 2, OQ-14): on by default; the
    // documented escape hatch is HUB_REQUIRE_TLS=0 (e.g. exotic
    // topologies with a remote TLS proxy — see docs/deployment.md).
    let require_tls: bool = std::env::var("HUB_REQUIRE_TLS")
        .map(|v| v != "0")
        .unwrap_or(true);
    // Concurrent change-notification streams per API key (design §4).
    let max_event_streams_per_key: usize = std::env::var("HUB_MAX_EVENT_STREAMS_PER_KEY")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(lumenark_hub_api::DEFAULT_MAX_EVENT_STREAMS_PER_KEY);

    let pool = db::connect(&database_url).await?;
    db::migrate(&pool).await?;

    let store: Arc<dyn RenditionStore> = Arc::new(FilesystemStore::new(data_dir.as_str()));
    let state = AppState::new(pool, rate_limit_per_minute, store, max_rendition_bytes)
        .with_key_rate_limit(key_rate_limit_per_minute)
        .with_max_push_bytes(max_push_bytes)
        .with_gallery_page_size(gallery_page_size)
        .with_max_file_relay_bytes(max_file_relay_bytes)
        .with_file_request_ttl_seconds(file_request_ttl_seconds)
        .with_require_tls(require_tls)
        .with_max_event_streams_per_key(max_event_streams_per_key);

    // Housekeeping for store-and-forward file requests (M4 design §4):
    // cancel stale requests and purge relay copies at startup and then
    // periodically (at most hourly, at least minutely, always well within
    // the TTL).
    {
        let pool = state.pool.clone();
        let store = state.store.clone();
        let ttl = state.file_request_ttl_seconds;
        tokio::spawn(async move {
            let interval_secs = (ttl / 2).clamp(60, 3600) as u64;
            loop {
                match lumenark_hub_api::maintenance::housekeep_file_requests(&pool, &store, ttl)
                    .await
                {
                    Ok(n) if n > 0 => {
                        eprintln!("lumenark-hub: housekeeping cancelled {n} stale file requests");
                    }
                    Ok(_) => {}
                    Err(err) => eprintln!("lumenark-hub: housekeeping error: {err:?}"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
            }
        });
    }

    let app = router(state);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    eprintln!(
        "lumenark-hub listening on http://{bind} (rate limit {rate_limit_per_minute}/min per IP, \
         {key_rate_limit_per_minute}/min per key, data dir {data_dir})"
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}
