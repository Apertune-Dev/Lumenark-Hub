//! HTTP API for Lumenark Hub (M1 design §2, §4, §8): axum routers, the
//! ed25519-v1 signed-request auth middleware, rate limiting, and the JSON
//! error format.

pub mod auth;
pub mod error;
pub mod routes;

use governor::DefaultKeyedRateLimiter;
use sqlx::PgPool;
use std::sync::Arc;

/// Shared application state for handlers and middleware.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// Per-IP rate limiter for the rate-limited endpoints (design §8).
    pub limiter: Arc<DefaultKeyedRateLimiter<String>>,
}

impl AppState {
    pub fn new(pool: PgPool, rate_limit_per_minute: u32) -> Self {
        let burst =
            std::num::NonZeroU32::new(rate_limit_per_minute).unwrap_or(std::num::NonZeroU32::MIN);
        let quota = governor::Quota::per_minute(burst);
        Self {
            pool,
            limiter: Arc::new(governor::RateLimiter::keyed(quota)),
        }
    }
}

/// Build the full `/api/v1` router (design §2).
pub fn router(state: AppState) -> axum::Router {
    routes::router(state)
}
