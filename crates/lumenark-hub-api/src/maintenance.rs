//! Background housekeeping for store-and-forward file requests
//! (M4 design §4): stale pending or never-downloaded ready requests are
//! cancelled and their relay copies purged, bounding Hub disk usage.
//! Client-side cache TTL enforcement is Lumenark-app scope (OQ-8); this
//! only bounds what the Hub holds.

use chrono::{Duration, Utc};
use lumenark_hub_db as db;
use lumenark_hub_storage::{RenditionStore, relay_key};
use sqlx::PgPool;
use std::sync::Arc;

use crate::error::ApiError;

/// Cancel file requests stale beyond `ttl_seconds` (pending, or ready but
/// never downloaded) and purge their relay copies. Returns the number of
/// requests cancelled. Run at startup and periodically by the server
/// binary; tests call it directly.
pub async fn housekeep_file_requests(
    pool: &PgPool,
    store: &Arc<dyn RenditionStore>,
    ttl_seconds: i64,
) -> Result<usize, ApiError> {
    let older_than = Utc::now() - Duration::seconds(ttl_seconds.max(1));
    let mut conn = pool.acquire().await?;
    let stale = db::list_stale_file_requests(&mut conn, older_than).await?;
    let mut cancelled = 0;
    for request in &stale {
        if db::cancel_file_request(&mut conn, request.id).await? {
            cancelled += 1;
        }
        if let Err(err) = store.delete(&relay_key(request.id)).await {
            eprintln!(
                "lumenark-hub: relay purge error for file request {}: {err}",
                request.id
            );
        }
    }
    Ok(cancelled)
}
