//! Lumenark Hub server binary: configuration and wiring (M1 design §9).
//! Binds to localhost by default; TLS termination via reverse proxy is
//! documented with M6 packaging.

use lumenark_hub_api::{AppState, router};
use lumenark_hub_db as db;
use std::net::SocketAddr;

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

    let pool = db::connect(&database_url).await?;
    db::migrate(&pool).await?;

    let state = AppState::new(pool, rate_limit_per_minute);
    let app = router(state);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    eprintln!("lumenark-hub listening on http://{bind} (rate limit {rate_limit_per_minute}/min)");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
