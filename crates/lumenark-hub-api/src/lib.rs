//! HTTP API for Lumenark Hub (M1 design §2, §4, §8; M2 design §3–§4): axum
//! routers, the ed25519-v1 signed-request auth middleware, rate limiting,
//! and the JSON error format.

pub mod auth;
pub mod error;
pub mod gallery;
pub mod routes;

use governor::DefaultKeyedRateLimiter;
use lumenark_hub_storage::RenditionStore;
use sqlx::PgPool;
use std::sync::Arc;

/// Default per-IP+token limit for guest contribution routes (M2 design §8).
pub const DEFAULT_CONTRIBUTION_LIMIT_PER_MIN: u32 = 30;

/// Shared application state for handlers and middleware.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// Per-IP rate limiter for the rate-limited endpoints (design §8).
    pub limiter: Arc<DefaultKeyedRateLimiter<String>>,
    /// Stricter limiter for guest contribution routes, keyed by IP + share
    /// token (M2 design §8).
    pub contribution_limiter: Arc<DefaultKeyedRateLimiter<String>>,
    /// Rendition byte storage (ADR-010).
    pub store: Arc<dyn RenditionStore>,
    /// Maximum accepted rendition upload size in bytes
    /// (`HUB_MAX_RENDITION_BYTES`).
    pub max_rendition_bytes: usize,
    /// Maximum request body the auth middleware buffers for hashing; must
    /// fit the largest rendition upload plus slack (M1 design §4).
    pub max_body_bytes: usize,
    /// Gallery grid page size (`HUB_GALLERY_PAGE_SIZE`).
    pub gallery_page_size: usize,
}

impl AppState {
    pub fn new(
        pool: PgPool,
        rate_limit_per_minute: u32,
        store: Arc<dyn RenditionStore>,
        max_rendition_bytes: usize,
    ) -> Self {
        let burst =
            std::num::NonZeroU32::new(rate_limit_per_minute).unwrap_or(std::num::NonZeroU32::MIN);
        let contribution_burst = std::num::NonZeroU32::new(DEFAULT_CONTRIBUTION_LIMIT_PER_MIN)
            .unwrap_or(std::num::NonZeroU32::MIN);
        Self {
            pool,
            limiter: Arc::new(governor::RateLimiter::keyed(governor::Quota::per_minute(
                burst,
            ))),
            contribution_limiter: Arc::new(governor::RateLimiter::keyed(
                governor::Quota::per_minute(contribution_burst),
            )),
            store,
            max_rendition_bytes,
            max_body_bytes: max_rendition_bytes.saturating_add(1024 * 1024),
            gallery_page_size: 100,
        }
    }

    /// Override the gallery page size (tests and `HUB_GALLERY_PAGE_SIZE`).
    pub fn with_gallery_page_size(mut self, size: usize) -> Self {
        self.gallery_page_size = size.max(1);
        self
    }

    /// Override the contribution rate limit (tests).
    pub fn with_contribution_limit(mut self, per_minute: u32) -> Self {
        let burst = std::num::NonZeroU32::new(per_minute).unwrap_or(std::num::NonZeroU32::MIN);
        self.contribution_limiter = Arc::new(governor::RateLimiter::keyed(
            governor::Quota::per_minute(burst),
        ));
        self
    }
}

/// Build the full router: API under `/api/v1`, public gallery under `/s`.
pub fn router(state: AppState) -> axum::Router {
    let api = routes::router(state.clone());
    let gallery = gallery::router(state);
    api.nest("/s", gallery)
}
