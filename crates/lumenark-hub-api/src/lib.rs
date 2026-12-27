//! HTTP API for Lumenark Hub (M1 design §2, §8; M2 design §3–§4; M3.5/ADR-012):
//! axum routers, the bearer API key auth middleware, rate limiting, and the
//! JSON error format.

pub mod auth;
pub mod error;
pub mod events;
pub mod gallery;
pub mod maintenance;
pub mod routes;

use governor::DefaultKeyedRateLimiter;
use lumenark_hub_storage::RenditionStore;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Default per-IP+token limit for guest contribution routes (M2 design §8).
pub const DEFAULT_CONTRIBUTION_LIMIT_PER_MIN: u32 = 30;

/// Default per-key rate limit for authenticated API requests
/// (desktop-client-support design §H2). Override with
/// `HUB_KEY_RATE_LIMIT_PER_MIN`.
pub const DEFAULT_KEY_RATE_LIMIT_PER_MIN: u32 = 600;

/// Default maximum push body size in bytes (desktop-client-support design
/// §H4): edit graphs with painted masks can exceed axum's 2 MiB default.
/// Override with `HUB_MAX_PUSH_BYTES`.
pub const DEFAULT_MAX_PUSH_BYTES: usize = 32 * 1024 * 1024;

/// Default maximum file-relay upload size: 512 MiB (M4 design §4;
/// originals are large). Override with `HUB_MAX_FILE_RELAY_BYTES`.
pub const DEFAULT_MAX_FILE_RELAY_BYTES: usize = 512 * 1024 * 1024;

/// Default stale file-request TTL for housekeeping: 7 days (M4 design §4).
/// Override with `HUB_FILE_REQUEST_TTL_SECONDS`.
pub const DEFAULT_FILE_REQUEST_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

/// Default cap on concurrent change-notification streams per API key
/// (change-notifications design §4). Override with
/// `HUB_MAX_EVENT_STREAMS_PER_KEY`.
pub const DEFAULT_MAX_EVENT_STREAMS_PER_KEY: usize = 4;

/// Default heartbeat interval for notification streams (design §5):
/// comment lines that keep proxies and NAT state tables from dropping
/// idle connections.
pub const DEFAULT_EVENT_HEARTBEAT: Duration = Duration::from_secs(20);

/// Ring-buffer capacity of the in-process change-hint broadcast channel.
/// Lagging receivers miss hints (best-effort by spec); the next pull
/// recovers everything.
pub const EVENT_BROADCAST_CAPACITY: usize = 256;

/// Shared application state for handlers and middleware.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// Per-IP rate limiter for the rate-limited endpoints (design §8).
    pub limiter: Arc<DefaultKeyedRateLimiter<String>>,
    /// Per-key rate limiter for authenticated requests
    /// (desktop-client-support design §H2, `HUB_KEY_RATE_LIMIT_PER_MIN`).
    pub key_limiter: Arc<DefaultKeyedRateLimiter<String>>,
    /// Stricter limiter for guest contribution routes, keyed by IP + share
    /// token (M2 design §8).
    pub contribution_limiter: Arc<DefaultKeyedRateLimiter<String>>,
    /// Rendition byte storage (ADR-010); relayed file-request blobs live
    /// under the same root in the `relay/` prefix (M4 design §4).
    pub store: Arc<dyn RenditionStore>,
    /// Maximum accepted rendition upload size in bytes
    /// (`HUB_MAX_RENDITION_BYTES`).
    pub max_rendition_bytes: usize,
    /// Gallery grid page size (`HUB_GALLERY_PAGE_SIZE`).
    pub gallery_page_size: usize,
    /// Maximum accepted file-relay upload size in bytes
    /// (`HUB_MAX_FILE_RELAY_BYTES`, M4 design §4).
    pub max_file_relay_bytes: usize,
    /// Maximum accepted change-push body size in bytes
    /// (`HUB_MAX_PUSH_BYTES`, desktop-client-support design §H4).
    pub max_push_bytes: usize,
    /// Stale file-request TTL in seconds for housekeeping
    /// (`HUB_FILE_REQUEST_TTL_SECONDS`, M4 design §4).
    pub file_request_ttl_seconds: i64,
    /// TLS peer enforcement (M6 slice 2, OQ-14): when on, plain-HTTP
    /// requests from non-loopback peers are refused with 426
    /// `tls_required`. Default on; `HUB_REQUIRE_TLS=0` disables.
    pub require_tls: bool,
    /// Change-notification broadcast sender (change-notifications design
    /// §4; desktop-client-support slice 5, H5): push paths publish hints
    /// here; stream tasks subscribe and filter by audience.
    pub events_tx: tokio::sync::broadcast::Sender<events::EventHint>,
    /// Open notification streams per API key (stream cap accounting).
    pub event_stream_counts: Arc<Mutex<HashMap<uuid::Uuid, usize>>>,
    /// Concurrent notification streams allowed per API key
    /// (`HUB_MAX_EVENT_STREAMS_PER_KEY`).
    pub max_event_streams_per_key: usize,
    /// Heartbeat interval for notification streams (tests override).
    pub event_heartbeat: Duration,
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
        let key_burst = std::num::NonZeroU32::new(DEFAULT_KEY_RATE_LIMIT_PER_MIN)
            .unwrap_or(std::num::NonZeroU32::MIN);
        Self {
            pool,
            limiter: Arc::new(governor::RateLimiter::keyed(governor::Quota::per_minute(
                burst,
            ))),
            key_limiter: Arc::new(governor::RateLimiter::keyed(governor::Quota::per_minute(
                key_burst,
            ))),
            contribution_limiter: Arc::new(governor::RateLimiter::keyed(
                governor::Quota::per_minute(contribution_burst),
            )),
            store,
            max_rendition_bytes,
            gallery_page_size: 100,
            max_file_relay_bytes: DEFAULT_MAX_FILE_RELAY_BYTES,
            max_push_bytes: DEFAULT_MAX_PUSH_BYTES,
            file_request_ttl_seconds: DEFAULT_FILE_REQUEST_TTL_SECONDS,
            require_tls: true,
            events_tx: tokio::sync::broadcast::channel(EVENT_BROADCAST_CAPACITY).0,
            event_stream_counts: Arc::new(Mutex::new(HashMap::new())),
            max_event_streams_per_key: DEFAULT_MAX_EVENT_STREAMS_PER_KEY,
            event_heartbeat: DEFAULT_EVENT_HEARTBEAT,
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

    /// Override the per-key rate limit (tests and
    /// `HUB_KEY_RATE_LIMIT_PER_MIN`).
    pub fn with_key_rate_limit(mut self, per_minute: u32) -> Self {
        let burst = std::num::NonZeroU32::new(per_minute).unwrap_or(std::num::NonZeroU32::MIN);
        self.key_limiter = Arc::new(governor::RateLimiter::keyed(governor::Quota::per_minute(
            burst,
        )));
        self
    }

    /// Override the maximum change-push body size (tests and
    /// `HUB_MAX_PUSH_BYTES`).
    pub fn with_max_push_bytes(mut self, bytes: usize) -> Self {
        self.max_push_bytes = bytes.max(1);
        self
    }

    /// Override the maximum file-relay upload size (tests and
    /// `HUB_MAX_FILE_RELAY_BYTES`).
    pub fn with_max_file_relay_bytes(mut self, bytes: usize) -> Self {
        self.max_file_relay_bytes = bytes.max(1);
        self
    }

    /// Override the stale file-request TTL (tests and
    /// `HUB_FILE_REQUEST_TTL_SECONDS`).
    pub fn with_file_request_ttl_seconds(mut self, seconds: i64) -> Self {
        self.file_request_ttl_seconds = seconds.max(1);
        self
    }

    /// Override TLS peer enforcement (tests and `HUB_REQUIRE_TLS`).
    pub fn with_require_tls(mut self, on: bool) -> Self {
        self.require_tls = on;
        self
    }

    /// Override the concurrent notification stream cap per API key (tests
    /// and `HUB_MAX_EVENT_STREAMS_PER_KEY`).
    pub fn with_max_event_streams_per_key(mut self, cap: usize) -> Self {
        self.max_event_streams_per_key = cap.max(1);
        self
    }

    /// Override the notification stream heartbeat interval (tests).
    pub fn with_event_heartbeat(mut self, every: Duration) -> Self {
        self.event_heartbeat = every.max(Duration::from_millis(1));
        self
    }
}

/// Build the full router: API under `/api/v1`, public gallery under `/s`.
pub fn router(state: AppState) -> axum::Router {
    let api = routes::router(state.clone());
    let gallery = gallery::router(state.clone());
    // M6 slice 2 (OQ-14, design §2): TLS peer enforcement wraps the
    // whole router — API and gallery alike. Loopback peers (same-host
    // reverse proxies terminating TLS) and requests without peer info
    // (in-process tests) pass through.
    api.nest("/s", gallery)
        .layer(axum::middleware::from_fn_with_state(
            state,
            auth::require_tls,
        ))
}
