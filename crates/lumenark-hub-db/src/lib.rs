//! PostgreSQL access for Lumenark Hub: pool, append-only migrations, and
//! queries (M1 design §3). Queries are runtime-checked (`query`/`query_as`)
//! with integration tests against a real PostgreSQL; compile-time-checked
//! macros (`query!`) can be adopted later via sqlx offline mode.
//!
//! Query functions take `&mut PgConnection` so callers can wrap multi-step
//! workflows in a transaction (`&mut *tx` coerces via DerefMut).

use chrono::{DateTime, Utc};
use sqlx::postgres::PgPoolOptions;
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

/// Connect to PostgreSQL and return a pool.
pub async fn connect(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(5)
        .connect(database_url)
        .await
}

/// Apply pending migrations. A database migrated by a newer Hub is refused
/// with a version error (platform spec, schema upgrades).
pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!().run(pool).await
}

/// A row of `device_keys`.
///
/// M3.5 (ADR-012): `public_key` is `None` for bearer keys (registered by
/// `key_hash` only) and `Some` for signing-era rows; `key_hash` is the
/// SHA-256 of the client-generated API key (`None` for signing-era rows).
#[derive(Debug, FromRow)]
pub struct DeviceKeyRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub public_key: Option<Vec<u8>>,
    pub key_hash: Option<Vec<u8>>,
    pub label: String,
    pub algorithm: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

/// A row of `pairing_codes`.
#[derive(Debug, FromRow)]
pub struct PairingCodeRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub code_hash: Vec<u8>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
    pub attempts: i32,
}

/// A row of `recovery_codes`.
#[derive(Debug, FromRow)]
pub struct RecoveryCodeRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub code_hash: Vec<u8>,
    pub created_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
}

/// Number of users — enrollment is open only while this is zero
/// (identity spec, owner enrollment).
pub async fn count_users(conn: &mut PgConnection) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users")
        .fetch_one(conn)
        .await
}

/// Create a user and return its id.
pub async fn create_user(conn: &mut PgConnection) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>("INSERT INTO users DEFAULT VALUES RETURNING id")
        .fetch_one(conn)
        .await
}

/// Mark a user as (or unmark as) the Hub owner (desktop-client-support
/// slice 2, H1). Returns true when the user exists.
pub async fn set_hub_owner(
    conn: &mut PgConnection,
    user_id: Uuid,
    is_owner: bool,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE users SET is_hub_owner = $2 WHERE id = $1")
        .bind(user_id)
        .bind(is_owner)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Whether a user is the Hub owner (desktop-client-support slice 2, H1).
/// Missing users are not owners.
pub async fn is_hub_owner(conn: &mut PgConnection, user_id: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT COALESCE((SELECT is_hub_owner FROM users WHERE id = $1), false)",
    )
    .bind(user_id)
    .fetch_one(conn)
    .await
}

/// Register a device key for a user; returns the new key id.
pub async fn add_device_key(
    conn: &mut PgConnection,
    user_id: Uuid,
    public_key: &[u8],
    label: &str,
    algorithm: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO device_keys (user_id, public_key, label, algorithm)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(user_id)
    .bind(public_key)
    .bind(label)
    .bind(algorithm)
    .fetch_one(conn)
    .await
}

/// List a user's device keys, oldest first.
pub async fn list_device_keys(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Vec<DeviceKeyRow>, sqlx::Error> {
    sqlx::query_as::<_, DeviceKeyRow>(
        "SELECT id, user_id, public_key, key_hash, label, algorithm, created_at, revoked_at
         FROM device_keys WHERE user_id = $1 ORDER BY created_at",
    )
    .bind(user_id)
    .fetch_all(conn)
    .await
}

/// Find one device key by id.
pub async fn find_device_key(
    conn: &mut PgConnection,
    key_id: Uuid,
) -> Result<Option<DeviceKeyRow>, sqlx::Error> {
    sqlx::query_as::<_, DeviceKeyRow>(
        "SELECT id, user_id, public_key, key_hash, label, algorithm, created_at, revoked_at
         FROM device_keys WHERE id = $1",
    )
    .bind(key_id)
    .fetch_optional(conn)
    .await
}

/// A device key row for bearer authentication (M3.5, design §4): everything
/// the auth path needs, without the signing-era `public_key` column (NULL for
/// bearer keys). `DeviceKeyRow` keeps its original shape until the auth-switch
/// slice migrates it.
#[derive(Debug, FromRow)]
pub struct DeviceKeyAuthRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub label: String,
    pub algorithm: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

/// Register a device key by its SHA-256 hash (M3.5 bearer model, design §4).
/// Additive alongside `add_device_key`; the auth-switch slice moves all
/// callers over and removes the signing-era variant.
pub async fn add_device_key_with_hash(
    conn: &mut PgConnection,
    user_id: Uuid,
    key_hash: &[u8],
    label: &str,
    algorithm: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO device_keys (user_id, key_hash, label, algorithm)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(user_id)
    .bind(key_hash)
    .bind(label)
    .bind(algorithm)
    .fetch_one(conn)
    .await
}

/// Find one device key by its SHA-256 hash (M3.5 bearer authentication).
pub async fn find_device_key_by_hash(
    conn: &mut PgConnection,
    key_hash: &[u8],
) -> Result<Option<DeviceKeyAuthRow>, sqlx::Error> {
    sqlx::query_as::<_, DeviceKeyAuthRow>(
        "SELECT id, user_id, label, algorithm, created_at, revoked_at
         FROM device_keys WHERE key_hash = $1",
    )
    .bind(key_hash)
    .fetch_optional(conn)
    .await
}

/// Revoke a device key (sets `revoked_at`); returns whether a row was updated.
pub async fn revoke_device_key(conn: &mut PgConnection, key_id: Uuid) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE device_keys SET revoked_at = now()
         WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(key_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Revoke every active key of a user (recovery flow, design §7).
pub async fn revoke_all_keys_of_user(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE device_keys SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected())
}

/// Store a pairing code hash; returns the row id (design §6).
pub async fn insert_pairing_code(
    conn: &mut PgConnection,
    user_id: Uuid,
    code_hash: &[u8],
    expires_at: DateTime<Utc>,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO pairing_codes (user_id, code_hash, expires_at)
         VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(user_id)
    .bind(code_hash)
    .bind(expires_at)
    .fetch_one(conn)
    .await
}

/// Find a pairing code row by its hash.
pub async fn find_pairing_code(
    conn: &mut PgConnection,
    code_hash: &[u8],
) -> Result<Option<PairingCodeRow>, sqlx::Error> {
    sqlx::query_as::<_, PairingCodeRow>(
        "SELECT id, user_id, code_hash, created_at, expires_at, used_at, attempts
         FROM pairing_codes WHERE code_hash = $1",
    )
    .bind(code_hash)
    .fetch_optional(conn)
    .await
}

/// Atomically claim a pairing code for redemption; returns false if another
/// transaction claimed it first.
pub async fn claim_pairing_code(conn: &mut PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE pairing_codes SET used_at = now()
         WHERE id = $1 AND used_at IS NULL",
    )
    .bind(id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Record a failed redemption attempt; invalidates the code at 5 attempts
/// (design §6). Returns the new attempt count.
pub async fn record_pairing_failure(conn: &mut PgConnection, id: Uuid) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar::<_, i32>(
        "UPDATE pairing_codes
         SET attempts = attempts + 1,
             used_at = CASE WHEN attempts + 1 >= 5 THEN now() ELSE used_at END
         WHERE id = $1
         RETURNING attempts",
    )
    .bind(id)
    .fetch_one(conn)
    .await
}

/// Store a recovery code hash (design §7).
pub async fn insert_recovery_code(
    conn: &mut PgConnection,
    user_id: Uuid,
    code_hash: &[u8],
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO recovery_codes (user_id, code_hash) VALUES ($1, $2) RETURNING id",
    )
    .bind(user_id)
    .bind(code_hash)
    .fetch_one(conn)
    .await
}

/// Find an unused recovery code row by its hash.
pub async fn find_active_recovery_code(
    conn: &mut PgConnection,
    code_hash: &[u8],
) -> Result<Option<RecoveryCodeRow>, sqlx::Error> {
    sqlx::query_as::<_, RecoveryCodeRow>(
        "SELECT id, user_id, code_hash, created_at, used_at
         FROM recovery_codes WHERE code_hash = $1 AND used_at IS NULL",
    )
    .bind(code_hash)
    .fetch_optional(conn)
    .await
}

/// Mark a recovery code as used.
pub async fn mark_recovery_code_used(conn: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE recovery_codes SET used_at = now() WHERE id = $1")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Invalidate all active recovery codes of a user (desktop-client-support
/// slice 5, H7: recovery-code rotation).
pub async fn invalidate_recovery_codes_of_user(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE recovery_codes SET used_at = now() WHERE user_id = $1 AND used_at IS NULL")
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Append an audit log entry (platform spec, audit log).
pub async fn record_audit(
    conn: &mut PgConnection,
    actor_key_id: Option<Uuid>,
    action: &str,
    target: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO audit_log (actor_key_id, action, target) VALUES ($1, $2, $3)")
        .bind(actor_key_id)
        .bind(action)
        .bind(target)
        .execute(conn)
        .await?;
    Ok(())
}

/// Record an audit entry with a structured details payload (M5 conflict
/// auditing, design §4). Same semantics as [`record_audit`] plus details.
pub async fn record_audit_with_details(
    conn: &mut PgConnection,
    actor_key_id: Option<Uuid>,
    action: &str,
    target: Option<Uuid>,
    details: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_log (actor_key_id, action, target, details)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(actor_key_id)
    .bind(action)
    .bind(target)
    .bind(details)
    .execute(conn)
    .await?;
    Ok(())
}

/// Count audit log entries for an action (tests and the audit endpoint).
pub async fn count_audit_actions(
    conn: &mut PgConnection,
    action: &str,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log WHERE action = $1")
        .bind(action)
        .fetch_one(conn)
        .await
}

/// A row of `audit_log` (serializable for the audit endpoint).
#[derive(Debug, FromRow, serde::Serialize)]
pub struct AuditRow {
    pub id: i64,
    pub actor_key_id: Option<Uuid>,
    pub action: String,
    pub target: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    /// Structured details (M5 conflict entries carry project_id, record_id,
    /// outcome, …); NULL for pre-M5 entries.
    pub details: Option<serde_json::Value>,
}

/// List the most recent audit entries, newest first.
pub async fn list_audit(conn: &mut PgConnection, limit: i64) -> Result<Vec<AuditRow>, sqlx::Error> {
    sqlx::query_as::<_, AuditRow>(
        "SELECT id, actor_key_id, action, target, created_at, details
         FROM audit_log ORDER BY id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(conn)
    .await
}

/// List a project's audit entries, newest first (M5 design §4): rows whose
/// target is the project id, or whose details carry the project id (M5
/// conflict entries). `target` is a UUID column (migration 0102).
pub async fn list_project_audit(
    conn: &mut PgConnection,
    project_id: Uuid,
    limit: i64,
) -> Result<Vec<AuditRow>, sqlx::Error> {
    sqlx::query_as::<_, AuditRow>(
        "SELECT id, actor_key_id, action, target, created_at, details
         FROM audit_log
         WHERE target = $1 OR details->>'project_id' = $1::text
         ORDER BY id DESC
         LIMIT $2",
    )
    .bind(project_id)
    .bind(limit)
    .fetch_all(conn)
    .await
}

// ---------------------------------------------------------------------------
// M2 web gallery (design §2): collections, photos, renditions, shares.
// Contribution queries (comments, ratings, color tags) arrive with the
// contributions slice.
// ---------------------------------------------------------------------------

/// A row of `collections`.
#[derive(Debug, FromRow)]
pub struct CollectionRow {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

/// A row of `photos`.
#[derive(Debug, FromRow)]
pub struct PhotoRow {
    pub id: Uuid,
    pub collection_id: Uuid,
    pub title: String,
    pub caption: String,
    pub capture_time: Option<DateTime<Utc>>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    /// Soft-remove tombstone (M3): removed photos are no longer served.
    pub removed_at: Option<DateTime<Utc>>,
}

/// A row of `renditions`.
#[derive(Debug, FromRow)]
pub struct RenditionRow {
    pub id: Uuid,
    pub photo_id: Uuid,
    pub format: String,
    pub width: i32,
    pub height: i32,
    pub byte_size: i64,
    pub sha256: String,
    pub storage_key: String,
    pub created_at: DateTime<Utc>,
}

/// A row of `shares`.
#[derive(Debug, Clone, FromRow)]
pub struct ShareRow {
    pub id: Uuid,
    pub collection_id: Uuid,
    pub token_hash: Vec<u8>,
    pub tier: String,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub allow_location: bool,
    pub metadata_visibility: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// Create a collection and return its id.
pub async fn create_collection(
    conn: &mut PgConnection,
    owner_user_id: Uuid,
    name: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO collections (owner_user_id, name) VALUES ($1, $2) RETURNING id",
    )
    .bind(owner_user_id)
    .bind(name)
    .fetch_one(conn)
    .await
}

/// Find one collection by id.
pub async fn find_collection(
    conn: &mut PgConnection,
    collection_id: Uuid,
) -> Result<Option<CollectionRow>, sqlx::Error> {
    sqlx::query_as::<_, CollectionRow>(
        "SELECT id, owner_user_id, name, created_at FROM collections WHERE id = $1",
    )
    .bind(collection_id)
    .fetch_optional(conn)
    .await
}

/// Create a photo in a collection and return its id.
pub async fn create_photo(
    conn: &mut PgConnection,
    collection_id: Uuid,
    title: &str,
    caption: &str,
    capture_time: Option<DateTime<Utc>>,
    metadata: &serde_json::Value,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO photos (collection_id, title, caption, capture_time, metadata)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(collection_id)
    .bind(title)
    .bind(caption)
    .bind(capture_time)
    .bind(metadata)
    .fetch_one(conn)
    .await
}

/// Find one photo by id.
pub async fn find_photo(
    conn: &mut PgConnection,
    photo_id: Uuid,
) -> Result<Option<PhotoRow>, sqlx::Error> {
    sqlx::query_as::<_, PhotoRow>(
        "SELECT id, collection_id, title, caption, capture_time, metadata, created_at, removed_at
         FROM photos WHERE id = $1",
    )
    .bind(photo_id)
    .fetch_optional(conn)
    .await
}

/// List the photos of a collection, oldest first.
pub async fn list_photos(
    conn: &mut PgConnection,
    collection_id: Uuid,
) -> Result<Vec<PhotoRow>, sqlx::Error> {
    sqlx::query_as::<_, PhotoRow>(
        "SELECT id, collection_id, title, caption, capture_time, metadata, created_at, removed_at
         FROM photos WHERE collection_id = $1 ORDER BY created_at, id",
    )
    .bind(collection_id)
    .fetch_all(conn)
    .await
}

/// Insert a rendition, replacing any existing one for the same
/// (photo_id, format); returns the rendition id (M2 design §3).
pub async fn upsert_rendition(
    conn: &mut PgConnection,
    photo_id: Uuid,
    format: &str,
    width: i32,
    height: i32,
    byte_size: i64,
    sha256: &str,
    storage_key: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO renditions
             (photo_id, format, width, height, byte_size, sha256, storage_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (photo_id, format) DO UPDATE SET
             width = EXCLUDED.width,
             height = EXCLUDED.height,
             byte_size = EXCLUDED.byte_size,
             sha256 = EXCLUDED.sha256,
             storage_key = EXCLUDED.storage_key,
             created_at = now()
         RETURNING id",
    )
    .bind(photo_id)
    .bind(format)
    .bind(width)
    .bind(height)
    .bind(byte_size)
    .bind(sha256)
    .bind(storage_key)
    .fetch_one(conn)
    .await
}

/// Find the rendition of a photo in a given format.
pub async fn find_rendition(
    conn: &mut PgConnection,
    photo_id: Uuid,
    format: &str,
) -> Result<Option<RenditionRow>, sqlx::Error> {
    sqlx::query_as::<_, RenditionRow>(
        "SELECT id, photo_id, format, width, height, byte_size, sha256, storage_key, created_at
         FROM renditions WHERE photo_id = $1 AND format = $2",
    )
    .bind(photo_id)
    .bind(format)
    .fetch_optional(conn)
    .await
}

/// Storage keys of a photo's rendition rows, for post-commit file deletion
/// (photo-removal-file-deletion change).
pub async fn list_rendition_storage_keys(
    conn: &mut PgConnection,
    photo_id: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>("SELECT storage_key FROM renditions WHERE photo_id = $1")
        .bind(photo_id)
        .fetch_all(conn)
        .await
}

/// Delete all rendition rows of a photo; returns the number of rows removed.
/// The caller deletes the stored files itself (best effort, after commit).
pub async fn delete_renditions_for_photo(
    conn: &mut PgConnection,
    photo_id: Uuid,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query("DELETE FROM renditions WHERE photo_id = $1")
        .bind(photo_id)
        .execute(conn)
        .await?;
    Ok(result.rows_affected())
}

/// Delete one rendition row. Returns true when a row was removed. The caller
/// deletes the file from the object store itself (best effort, after commit).
pub async fn delete_rendition(
    conn: &mut PgConnection,
    photo_id: Uuid,
    format: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM renditions WHERE photo_id = $1 AND format = $2")
        .bind(photo_id)
        .bind(format)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Create a share and return its id. The caller generates the link token and
/// passes only its SHA-256 hash; the token itself is shown once (M2 design §4).
pub async fn create_share(
    conn: &mut PgConnection,
    collection_id: Uuid,
    token_hash: &[u8],
    tier: &str,
    expires_at: DateTime<Utc>,
    allow_location: bool,
    metadata_visibility: &serde_json::Value,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO shares
             (collection_id, token_hash, tier, expires_at, allow_location, metadata_visibility)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(collection_id)
    .bind(token_hash)
    .bind(tier)
    .bind(expires_at)
    .bind(allow_location)
    .bind(metadata_visibility)
    .fetch_one(conn)
    .await
}

/// Find a share by token hash. Revoked and expired shares are still returned;
/// callers enforce revocation and expiration (M2 design §4).
pub async fn find_share_by_token_hash(
    conn: &mut PgConnection,
    token_hash: &[u8],
) -> Result<Option<ShareRow>, sqlx::Error> {
    sqlx::query_as::<_, ShareRow>(
        "SELECT id, collection_id, token_hash, tier, expires_at, revoked_at,
                allow_location, metadata_visibility, created_at
         FROM shares WHERE token_hash = $1",
    )
    .bind(token_hash)
    .fetch_optional(conn)
    .await
}

/// List the shares of a collection, newest first.
pub async fn list_shares(
    conn: &mut PgConnection,
    collection_id: Uuid,
) -> Result<Vec<ShareRow>, sqlx::Error> {
    sqlx::query_as::<_, ShareRow>(
        "SELECT id, collection_id, token_hash, tier, expires_at, revoked_at,
                allow_location, metadata_visibility, created_at
         FROM shares WHERE collection_id = $1 ORDER BY created_at DESC, id",
    )
    .bind(collection_id)
    .fetch_all(conn)
    .await
}

/// Revoke a share, effective immediately; returns true when a row changed.
pub async fn revoke_share(conn: &mut PgConnection, share_id: Uuid) -> Result<bool, sqlx::Error> {
    let result =
        sqlx::query("UPDATE shares SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
            .bind(share_id)
            .execute(conn)
            .await?;
    Ok(result.rows_affected() > 0)
}

/// Find one share by id.
pub async fn find_share(
    conn: &mut PgConnection,
    share_id: Uuid,
) -> Result<Option<ShareRow>, sqlx::Error> {
    sqlx::query_as::<_, ShareRow>(
        "SELECT id, collection_id, token_hash, tier, expires_at, revoked_at,
                allow_location, metadata_visibility, created_at
         FROM shares WHERE id = $1",
    )
    .bind(share_id)
    .fetch_optional(conn)
    .await
}

/// List all shares owned by a user (across their collections), newest first.
/// Token hashes are selected for completeness but must never be serialized
/// by the API layer.
pub async fn list_shares_for_owner(
    conn: &mut PgConnection,
    owner_user_id: Uuid,
) -> Result<Vec<ShareRow>, sqlx::Error> {
    sqlx::query_as::<_, ShareRow>(
        "SELECT s.id, s.collection_id, s.token_hash, s.tier, s.expires_at, s.revoked_at,
                s.allow_location, s.metadata_visibility, s.created_at
         FROM shares s
         JOIN collections c ON c.id = s.collection_id
         WHERE c.owner_user_id = $1
         ORDER BY s.created_at DESC, s.id",
    )
    .bind(owner_user_id)
    .fetch_all(conn)
    .await
}

/// A photo row joined with its preferred rendition for gallery display
/// (M2 design §5): WebP preferred over JPEG.
#[derive(Debug, FromRow)]
pub struct GalleryPhotoRow {
    pub id: Uuid,
    pub title: String,
    pub caption: String,
    pub capture_time: Option<DateTime<Utc>>,
    pub metadata: serde_json::Value,
    pub format: String,
    pub storage_key: String,
    pub sha256: String,
    pub width: i32,
    pub height: i32,
}

/// Count photos of a collection that have at least one rendition and are not
/// soft-removed (M3 design §5).
pub async fn count_gallery_photos(
    conn: &mut PgConnection,
    collection_id: Uuid,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM photos p
         WHERE p.collection_id = $1
           AND p.removed_at IS NULL
           AND EXISTS (SELECT 1 FROM renditions r WHERE r.photo_id = p.id)",
    )
    .bind(collection_id)
    .fetch_one(conn)
    .await
}

/// List one gallery page of a collection: photos with their preferred
/// rendition (WebP first), oldest first (M2 design §5). Soft-removed photos
/// are excluded (M3 design §5).
pub async fn list_gallery_page(
    conn: &mut PgConnection,
    collection_id: Uuid,
    limit: i64,
    offset: i64,
) -> Result<Vec<GalleryPhotoRow>, sqlx::Error> {
    sqlx::query_as::<_, GalleryPhotoRow>(
        "SELECT p.id, p.title, p.caption, p.capture_time, p.metadata,
                r.format, r.storage_key, r.sha256, r.width, r.height
         FROM photos p
         JOIN LATERAL (
             SELECT format, storage_key, sha256, width, height
             FROM renditions
             WHERE photo_id = p.id
             ORDER BY CASE format WHEN 'webp' THEN 0 ELSE 1 END
             LIMIT 1
         ) r ON true
         WHERE p.collection_id = $1
           AND p.removed_at IS NULL
         ORDER BY p.created_at, p.id
         LIMIT $2 OFFSET $3",
    )
    .bind(collection_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(conn)
    .await
}

/// A row of `comments` (M2 design §2); serialized for the owner moderation
/// list (M3 design §4).
#[derive(Debug, FromRow, serde::Serialize)]
pub struct CommentRow {
    pub id: Uuid,
    pub share_id: Uuid,
    pub photo_id: Uuid,
    pub author_name: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub revision: i32,
    pub tombstone: bool,
}

/// List the visible comment thread of a photo within a share, oldest first.
pub async fn list_comments(
    conn: &mut PgConnection,
    share_id: Uuid,
    photo_id: Uuid,
) -> Result<Vec<CommentRow>, sqlx::Error> {
    sqlx::query_as::<_, CommentRow>(
        "SELECT id, share_id, photo_id, author_name, body, created_at, revision, tombstone
         FROM comments
         WHERE share_id = $1 AND photo_id = $2 AND NOT tombstone
         ORDER BY created_at, id",
    )
    .bind(share_id)
    .bind(photo_id)
    .fetch_all(conn)
    .await
}

/// Insert a guest comment; returns its id (M2 design §6).
pub async fn add_comment(
    conn: &mut PgConnection,
    share_id: Uuid,
    photo_id: Uuid,
    author_name: &str,
    body: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO comments (share_id, photo_id, author_name, body)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(share_id)
    .bind(photo_id)
    .bind(author_name)
    .bind(body)
    .fetch_one(conn)
    .await
}

/// A guest rating after insert/update.
#[derive(Debug, FromRow)]
pub struct RatingRow {
    pub value: i32,
    pub revision: i32,
}

/// Insert or update a guest rating (per share+photo+author); the revision
/// increments on every update (M2 design §6, ADR-007 per-author annotations).
pub async fn upsert_rating(
    conn: &mut PgConnection,
    share_id: Uuid,
    photo_id: Uuid,
    author_name: &str,
    value: i32,
) -> Result<RatingRow, sqlx::Error> {
    sqlx::query_as::<_, RatingRow>(
        "INSERT INTO ratings (share_id, photo_id, author_name, value)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (share_id, photo_id, author_name) DO UPDATE SET
             value = EXCLUDED.value,
             revision = ratings.revision + 1,
             updated_at = now()
         RETURNING value, revision",
    )
    .bind(share_id)
    .bind(photo_id)
    .bind(author_name)
    .bind(value)
    .fetch_one(conn)
    .await
}

/// A guest color tag after insert/update.
#[derive(Debug, FromRow)]
pub struct ColorTagRow {
    pub color: String,
    pub revision: i32,
}

/// Insert or update a guest color tag (per share+photo+author).
pub async fn upsert_color_tag(
    conn: &mut PgConnection,
    share_id: Uuid,
    photo_id: Uuid,
    author_name: &str,
    color: &str,
) -> Result<ColorTagRow, sqlx::Error> {
    sqlx::query_as::<_, ColorTagRow>(
        "INSERT INTO color_tags (share_id, photo_id, author_name, color)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (share_id, photo_id, author_name) DO UPDATE SET
             color = EXCLUDED.color,
             revision = color_tags.revision + 1,
             updated_at = now()
         RETURNING color, revision",
    )
    .bind(share_id)
    .bind(photo_id)
    .bind(author_name)
    .bind(color)
    .fetch_one(conn)
    .await
}

// ---------------------------------------------------------------------------
// M3 sharing management & contribution lifecycle (M3 design §2–§6).
// ---------------------------------------------------------------------------

/// A row of `guest_sessions` (M3 design §3).
#[derive(Debug, Clone, FromRow)]
pub struct GuestSessionRow {
    pub id: Uuid,
    pub share_id: Uuid,
    pub author_name: String,
    pub secret_hash: Vec<u8>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// Issue or rotate a guest session for (share, author_name); returns the
/// session id. Re-issuing replaces the secret (M3 design §3).
pub async fn create_guest_session(
    conn: &mut PgConnection,
    share_id: Uuid,
    author_name: &str,
    secret_hash: &[u8],
    expires_at: DateTime<Utc>,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO guest_sessions (share_id, author_name, secret_hash, expires_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (share_id, author_name) DO UPDATE SET
             secret_hash = EXCLUDED.secret_hash,
             created_at = now(),
             expires_at = EXCLUDED.expires_at
         RETURNING id",
    )
    .bind(share_id)
    .bind(author_name)
    .bind(secret_hash)
    .bind(expires_at)
    .fetch_one(conn)
    .await
}

/// Find a guest session by share + secret hash (cookie verification).
pub async fn find_guest_session_by_secret(
    conn: &mut PgConnection,
    share_id: Uuid,
    secret_hash: &[u8],
) -> Result<Option<GuestSessionRow>, sqlx::Error> {
    sqlx::query_as::<_, GuestSessionRow>(
        "SELECT id, share_id, author_name, secret_hash, created_at, expires_at
         FROM guest_sessions WHERE share_id = $1 AND secret_hash = $2",
    )
    .bind(share_id)
    .bind(secret_hash)
    .fetch_optional(conn)
    .await
}

/// Find a guest session by share + author name (name-claim check).
pub async fn find_guest_session_by_name(
    conn: &mut PgConnection,
    share_id: Uuid,
    author_name: &str,
) -> Result<Option<GuestSessionRow>, sqlx::Error> {
    sqlx::query_as::<_, GuestSessionRow>(
        "SELECT id, share_id, author_name, secret_hash, created_at, expires_at
         FROM guest_sessions WHERE share_id = $1 AND author_name = $2",
    )
    .bind(share_id)
    .bind(author_name)
    .fetch_optional(conn)
    .await
}

/// Find one comment by id (guest edit/delete ownership checks).
pub async fn find_comment(
    conn: &mut PgConnection,
    comment_id: Uuid,
) -> Result<Option<CommentRow>, sqlx::Error> {
    sqlx::query_as::<_, CommentRow>(
        "SELECT id, share_id, photo_id, author_name, body, created_at, revision, tombstone
         FROM comments WHERE id = $1",
    )
    .bind(comment_id)
    .fetch_optional(conn)
    .await
}

/// Update a comment body, incrementing the revision; fails (false) when the
/// comment is tombstoned (M3 design §4).
pub async fn update_comment_body(
    conn: &mut PgConnection,
    comment_id: Uuid,
    body: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE comments SET body = $2, revision = revision + 1
         WHERE id = $1 AND NOT tombstone",
    )
    .bind(comment_id)
    .bind(body)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Set or clear a comment tombstone (guest delete / owner moderation).
pub async fn set_comment_tombstone(
    conn: &mut PgConnection,
    comment_id: Uuid,
    tombstone: bool,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE comments SET tombstone = $2 WHERE id = $1")
        .bind(comment_id)
        .bind(tombstone)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// List all comments of a share including tombstoned ones (owner moderation).
pub async fn list_moderation_comments(
    conn: &mut PgConnection,
    share_id: Uuid,
) -> Result<Vec<CommentRow>, sqlx::Error> {
    sqlx::query_as::<_, CommentRow>(
        "SELECT id, share_id, photo_id, author_name, body, created_at, revision, tombstone
         FROM comments WHERE share_id = $1 ORDER BY created_at, id",
    )
    .bind(share_id)
    .fetch_all(conn)
    .await
}

/// A rating row for moderation lists and lookups (M3 design §4).
#[derive(Debug, Clone, FromRow, serde::Serialize)]
pub struct RatingEntryRow {
    pub id: Uuid,
    pub share_id: Uuid,
    pub photo_id: Uuid,
    pub author_name: String,
    pub value: i32,
    pub revision: i32,
    pub updated_at: DateTime<Utc>,
    pub hidden: bool,
}

/// A color-tag row for moderation lists and lookups.
#[derive(Debug, Clone, FromRow, serde::Serialize)]
pub struct ColorTagEntryRow {
    pub id: Uuid,
    pub share_id: Uuid,
    pub photo_id: Uuid,
    pub author_name: String,
    pub color: String,
    pub revision: i32,
    pub updated_at: DateTime<Utc>,
    pub hidden: bool,
}

/// Find one rating by id.
pub async fn find_rating(
    conn: &mut PgConnection,
    rating_id: Uuid,
) -> Result<Option<RatingEntryRow>, sqlx::Error> {
    sqlx::query_as::<_, RatingEntryRow>(
        "SELECT id, share_id, photo_id, author_name, value, revision, updated_at, hidden
         FROM ratings WHERE id = $1",
    )
    .bind(rating_id)
    .fetch_optional(conn)
    .await
}

/// Find one color tag by id.
pub async fn find_color_tag(
    conn: &mut PgConnection,
    color_tag_id: Uuid,
) -> Result<Option<ColorTagEntryRow>, sqlx::Error> {
    sqlx::query_as::<_, ColorTagEntryRow>(
        "SELECT id, share_id, photo_id, author_name, color, revision, updated_at, hidden
         FROM color_tags WHERE id = $1",
    )
    .bind(color_tag_id)
    .fetch_optional(conn)
    .await
}

/// Set or clear a rating's hidden flag (owner moderation / guest delete).
pub async fn set_rating_hidden(
    conn: &mut PgConnection,
    rating_id: Uuid,
    hidden: bool,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE ratings SET hidden = $2 WHERE id = $1")
        .bind(rating_id)
        .bind(hidden)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Set or clear a color tag's hidden flag.
pub async fn set_color_tag_hidden(
    conn: &mut PgConnection,
    color_tag_id: Uuid,
    hidden: bool,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE color_tags SET hidden = $2 WHERE id = $1")
        .bind(color_tag_id)
        .bind(hidden)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// List all ratings of a share including hidden ones (owner moderation).
pub async fn list_moderation_ratings(
    conn: &mut PgConnection,
    share_id: Uuid,
) -> Result<Vec<RatingEntryRow>, sqlx::Error> {
    sqlx::query_as::<_, RatingEntryRow>(
        "SELECT id, share_id, photo_id, author_name, value, revision, updated_at, hidden
         FROM ratings WHERE share_id = $1 ORDER BY updated_at, id",
    )
    .bind(share_id)
    .fetch_all(conn)
    .await
}

/// List all color tags of a share including hidden ones (owner moderation).
pub async fn list_moderation_color_tags(
    conn: &mut PgConnection,
    share_id: Uuid,
) -> Result<Vec<ColorTagEntryRow>, sqlx::Error> {
    sqlx::query_as::<_, ColorTagEntryRow>(
        "SELECT id, share_id, photo_id, author_name, color, revision, updated_at, hidden
         FROM color_tags WHERE share_id = $1 ORDER BY updated_at, id",
    )
    .bind(share_id)
    .fetch_all(conn)
    .await
}

/// Visible contribution counts of a share (hidden/tombstoned excluded).
#[derive(Debug, Clone, Copy, FromRow, serde::Serialize)]
pub struct ContributionCounts {
    pub comments: i64,
    pub ratings: i64,
    pub color_tags: i64,
}

/// Count visible contributions of a share (M3 design §2).
pub async fn count_share_contributions(
    conn: &mut PgConnection,
    share_id: Uuid,
) -> Result<ContributionCounts, sqlx::Error> {
    sqlx::query_as::<_, ContributionCounts>(
        "SELECT
             (SELECT count(*) FROM comments
              WHERE share_id = $1 AND NOT tombstone) AS comments,
             (SELECT count(*) FROM ratings
              WHERE share_id = $1 AND NOT hidden) AS ratings,
             (SELECT count(*) FROM color_tags
              WHERE share_id = $1 AND NOT hidden) AS color_tags",
    )
    .bind(share_id)
    .fetch_one(conn)
    .await
}

/// Update a share's tier and/or expiration; NULL fields keep their current
/// value (M3 design §2). Returns true when the share exists.
pub async fn update_share(
    conn: &mut PgConnection,
    share_id: Uuid,
    tier: Option<&str>,
    expires_at: Option<DateTime<Utc>>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE shares SET
             tier = COALESCE($2, tier),
             expires_at = COALESCE($3, expires_at)
         WHERE id = $1",
    )
    .bind(share_id)
    .bind(tier)
    .bind(expires_at)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Soft-remove a photo (M3 design §5); returns true when a row changed.
pub async fn remove_photo(conn: &mut PgConnection, photo_id: Uuid) -> Result<bool, sqlx::Error> {
    let result =
        sqlx::query("UPDATE photos SET removed_at = now() WHERE id = $1 AND removed_at IS NULL")
            .bind(photo_id)
            .execute(conn)
            .await?;
    Ok(result.rows_affected() > 0)
}

// ---------------------------------------------------------------------------
// M4 collaboration & sync (design §1–§4): projects, collaborators, invite
// codes, the append-only change log, and store-and-forward file requests.
// ---------------------------------------------------------------------------

/// A row of `projects`.
#[derive(Debug, FromRow)]
pub struct ProjectRow {
    pub id: Uuid,
    pub owner_user_id: Uuid,
    pub name: String,
    pub original_sync_enabled: bool,
    pub file_cache_ttl_seconds: i32,
    /// H8: opt-in propagation of photo file deletion to other members'
    /// computers (default false).
    pub propagate_file_deletion: bool,
    pub created_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Create a collaborative project (M4 design §2); returns the project id.
pub async fn create_project(
    conn: &mut PgConnection,
    owner_user_id: Uuid,
    name: &str,
    original_sync_enabled: bool,
    file_cache_ttl_seconds: i32,
    propagate_file_deletion: bool,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO projects
             (owner_user_id, name, original_sync_enabled, file_cache_ttl_seconds,
              propagate_file_deletion)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(owner_user_id)
    .bind(name)
    .bind(original_sync_enabled)
    .bind(file_cache_ttl_seconds)
    .bind(propagate_file_deletion)
    .fetch_one(conn)
    .await
}

/// Lock a project row against concurrent writers (push-serialization change,
/// design §3): `SELECT … FOR UPDATE`. Every writer to a project's change log
/// or membership takes this lock as the first statement of its transaction,
/// so pushes, deletions, and authorization changes serialize per project and
/// sequence numbers commit in assignment order. Returns false when the
/// project row does not exist.
pub async fn lock_project_row(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let row = sqlx::query_scalar::<_, Uuid>("SELECT id FROM projects WHERE id = $1 FOR UPDATE")
        .bind(project_id)
        .fetch_optional(conn)
        .await?;
    Ok(row.is_some())
}

/// Find one project by id (including soft-deleted ones; callers check
/// `deleted_at`).
pub async fn find_project(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<Option<ProjectRow>, sqlx::Error> {
    sqlx::query_as::<_, ProjectRow>(
        "SELECT id, owner_user_id, name, original_sync_enabled, file_cache_ttl_seconds,
                propagate_file_deletion, created_at, deleted_at
         FROM projects WHERE id = $1",
    )
    .bind(project_id)
    .fetch_optional(conn)
    .await
}

/// List a user's projects: owned plus those where any of the user's device
/// keys holds an active collaboration membership; soft-deleted projects and
/// ended memberships are excluded (desktop-client-support slice 2, H1).
pub async fn list_projects_for_user(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Vec<ProjectRow>, sqlx::Error> {
    sqlx::query_as::<_, ProjectRow>(
        "SELECT p.id, p.owner_user_id, p.name, p.original_sync_enabled,
                p.file_cache_ttl_seconds, p.propagate_file_deletion, p.created_at, p.deleted_at
         FROM projects p
         WHERE p.deleted_at IS NULL AND (
             p.owner_user_id = $1 OR EXISTS (
                 SELECT 1 FROM project_collaborators c
                 JOIN device_keys k ON k.id = c.key_id
                 WHERE c.project_id = p.id AND k.user_id = $1
                   AND c.ended_at IS NULL))
         ORDER BY p.created_at",
    )
    .bind(user_id)
    .fetch_all(conn)
    .await
}

/// Update a project's name and/or settings; NULL fields keep their current
/// value (M4 design §2). Returns true when the project exists.
pub async fn update_project(
    conn: &mut PgConnection,
    project_id: Uuid,
    name: Option<&str>,
    original_sync_enabled: Option<bool>,
    file_cache_ttl_seconds: Option<i32>,
    propagate_file_deletion: Option<bool>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE projects SET
             name = COALESCE($2, name),
             original_sync_enabled = COALESCE($3, original_sync_enabled),
             file_cache_ttl_seconds = COALESCE($4, file_cache_ttl_seconds),
             propagate_file_deletion = COALESCE($5, propagate_file_deletion)
         WHERE id = $1",
    )
    .bind(project_id)
    .bind(name)
    .bind(original_sync_enabled)
    .bind(file_cache_ttl_seconds)
    .bind(propagate_file_deletion)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Soft-delete a project (M4 design §2); returns true when a row changed.
/// Tombstone change records and membership revocation are written by the
/// API layer in the same transaction.
pub async fn soft_delete_project(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result =
        sqlx::query("UPDATE projects SET deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
            .bind(project_id)
            .execute(conn)
            .await?;
    Ok(result.rows_affected() > 0)
}

/// A collaborator of a project, joined with key label and display name for
/// attribution display (M4 design §2), plus the membership role
/// (desktop-client-support slice 3, H3).
#[derive(Debug, FromRow)]
pub struct CollaboratorRow {
    pub key_id: Uuid,
    pub user_id: Uuid,
    pub key_label: String,
    pub display_name: String,
    pub role: String,
    pub added_at: DateTime<Utc>,
}

/// Add a collaborator (membership rows are per device key; access is
/// checked per user — desktop-client-support slice 2, H1) with the given
/// role (slice 3, H3). Re-adding a key whose membership ended revives the
/// row with the new role (re-invite); adding an already active key is a
/// no-op and returns false.
pub async fn add_collaborator(
    conn: &mut PgConnection,
    project_id: Uuid,
    key_id: Uuid,
    user_id: Uuid,
    role: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO project_collaborators (project_id, key_id, user_id, role)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (project_id, key_id) DO UPDATE
             SET ended_at = NULL, added_at = now(), role = EXCLUDED.role
             WHERE project_collaborators.ended_at IS NOT NULL",
    )
    .bind(project_id)
    .bind(key_id)
    .bind(user_id)
    .bind(role)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Change a member's role for the whole user: every active row of the user
/// in the project gets the new role (desktop-client-support slice 3, H3).
/// Returns the number of rows updated.
pub async fn set_collaborator_role(
    conn: &mut PgConnection,
    project_id: Uuid,
    user_id: Uuid,
    role: &str,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE project_collaborators SET role = $3
         WHERE project_id = $1 AND user_id = $2 AND ended_at IS NULL",
    )
    .bind(project_id)
    .bind(user_id)
    .bind(role)
    .execute(conn)
    .await?;
    Ok(result.rows_affected())
}

/// The active membership role of a user in a project (slice 3, H3), or
/// None when the user holds no active membership row (owners included).
pub async fn member_role(
    conn: &mut PgConnection,
    project_id: Uuid,
    user_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        "SELECT role FROM project_collaborators
         WHERE project_id = $1 AND user_id = $2 AND ended_at IS NULL
         ORDER BY added_at LIMIT 1",
    )
    .bind(project_id)
    .bind(user_id)
    .fetch_optional(conn)
    .await
}

/// End a collaborator's membership, effective immediately
/// (desktop-client-support slice 2, H1). Membership is per user: every
/// active row of the key's user in the project gets `ended_at` — records
/// are kept, not deleted, so former members stay distinguishable from
/// strangers. Returns true when at least one row was ended.
pub async fn remove_collaborator(
    conn: &mut PgConnection,
    project_id: Uuid,
    key_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE project_collaborators SET ended_at = now()
         WHERE project_id = $1 AND ended_at IS NULL
           AND user_id = (SELECT user_id FROM device_keys WHERE id = $2)",
    )
    .bind(project_id)
    .bind(key_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// End every collaborator membership of a project (project deletion
/// revokes all memberships, M4 design §2; records kept per
/// desktop-client-support slice 2, H1). Returns the number of rows ended.
pub async fn remove_all_collaborators(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE project_collaborators SET ended_at = now()
         WHERE project_id = $1 AND ended_at IS NULL",
    )
    .bind(project_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected())
}

/// List a project's active collaborators with key label, display name, and
/// role (ended memberships are excluded).
pub async fn list_collaborators(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<Vec<CollaboratorRow>, sqlx::Error> {
    sqlx::query_as::<_, CollaboratorRow>(
        "SELECT c.key_id, c.user_id, k.label AS key_label, u.display_name, c.role, c.added_at
         FROM project_collaborators c
         JOIN device_keys k ON k.id = c.key_id
         JOIN users u ON u.id = c.user_id
         WHERE c.project_id = $1 AND c.ended_at IS NULL
         ORDER BY c.added_at",
    )
    .bind(project_id)
    .fetch_all(conn)
    .await
}

/// Membership check (M4 design §2; per user since desktop-client-support
/// slice 2, H1): the key's user owns the project, or any of the user's
/// device keys holds an active collaboration membership. Soft-deleted
/// projects have no members. Key revocation is enforced upstream by the
/// auth middleware.
pub async fn is_project_member(
    conn: &mut PgConnection,
    project_id: Uuid,
    key_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
             SELECT 1 FROM projects p JOIN device_keys k ON k.id = $2
             WHERE p.id = $1 AND p.deleted_at IS NULL AND k.user_id = p.owner_user_id
         ) OR EXISTS (
             SELECT 1 FROM project_collaborators c
             JOIN projects p ON p.id = c.project_id
             JOIN device_keys k ON k.id = $2
             WHERE c.project_id = $1 AND c.user_id = k.user_id
               AND c.ended_at IS NULL AND p.deleted_at IS NULL
         )",
    )
    .bind(project_id)
    .bind(key_id)
    .fetch_one(conn)
    .await
}

/// All projects a key may sync — the inverse of `is_project_member`, same
/// per-user rule (owner via the key's user, or any active membership row
/// of the user; soft-deleted excluded). Used by the change-notifications
/// stream to compute the on-connect head events and membership filter
/// (design §3).
pub async fn list_project_ids_for_key(
    conn: &mut PgConnection,
    key_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT p.id FROM projects p
         WHERE p.deleted_at IS NULL AND (
             p.owner_user_id = (SELECT user_id FROM device_keys WHERE id = $1)
             OR EXISTS (
                 SELECT 1 FROM project_collaborators c
                 WHERE c.project_id = p.id
                   AND c.user_id = (SELECT user_id FROM device_keys WHERE id = $1)
                   AND c.ended_at IS NULL))
         ORDER BY p.created_at",
    )
    .bind(key_id)
    .fetch_all(conn)
    .await
}

/// The caller's membership state in a project (desktop-client-support
/// slice 4, H8): owner, active member, ended member (a former membership
/// record exists — removed, left, or the project was deleted), or stranger
/// (never a member). Used to answer former members with 403
/// `membership_ended` while strangers keep 404 (no existence leak).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipState {
    Owner,
    Member,
    Ended,
    Stranger,
}

pub async fn membership_state(
    conn: &mut PgConnection,
    project_id: Uuid,
    key_id: Uuid,
) -> Result<MembershipState, sqlx::Error> {
    let state = sqlx::query_scalar::<_, String>(
        "SELECT CASE
             WHEN EXISTS (
                 SELECT 1 FROM projects p JOIN device_keys k ON k.id = $2
                 WHERE p.id = $1 AND k.user_id = p.owner_user_id
             ) THEN 'owner'
             WHEN EXISTS (
                 SELECT 1 FROM project_collaborators c
                 JOIN device_keys k ON k.id = $2
                 WHERE c.project_id = $1 AND c.user_id = k.user_id
                   AND c.ended_at IS NULL
             ) THEN 'member'
             WHEN EXISTS (
                 SELECT 1 FROM project_collaborators c
                 JOIN device_keys k ON k.id = $2
                 WHERE c.project_id = $1 AND c.user_id = k.user_id
             ) THEN 'ended'
             ELSE 'stranger' END",
    )
    .bind(project_id)
    .bind(key_id)
    .fetch_one(conn)
    .await?;
    Ok(match state.as_str() {
        "owner" => MembershipState::Owner,
        "member" => MembershipState::Member,
        "ended" => MembershipState::Ended,
        _ => MembershipState::Stranger,
    })
}

/// Owner check for owner-only endpoints: the key belongs to the project's
/// owning user and the project is not soft-deleted.
pub async fn is_project_owner(
    conn: &mut PgConnection,
    project_id: Uuid,
    key_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
             SELECT 1 FROM projects p JOIN device_keys k ON k.id = $2
             WHERE p.id = $1 AND p.deleted_at IS NULL AND k.user_id = p.owner_user_id
         )",
    )
    .bind(project_id)
    .bind(key_id)
    .fetch_one(conn)
    .await
}

/// A row of `project_invite_codes`.
#[derive(Debug, FromRow)]
pub struct ProjectInviteCodeRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub code_hash: Vec<u8>,
    pub created_by_key_id: Uuid,
    pub role: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub redeemed_by_key_id: Option<Uuid>,
    pub attempts: i32,
}

/// Store a project invite code hash; returns the row id (M4 design §2).
/// `role` is the membership role the code grants (slice 3, H3).
pub async fn insert_project_invite_code(
    conn: &mut PgConnection,
    project_id: Uuid,
    code_hash: &[u8],
    created_by_key_id: Uuid,
    role: &str,
    expires_at: DateTime<Utc>,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO project_invite_codes
             (project_id, code_hash, created_by_key_id, role, expires_at)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(project_id)
    .bind(code_hash)
    .bind(created_by_key_id)
    .bind(role)
    .bind(expires_at)
    .fetch_one(conn)
    .await
}

/// Find a project invite code row by its hash.
pub async fn find_project_invite_code(
    conn: &mut PgConnection,
    code_hash: &[u8],
) -> Result<Option<ProjectInviteCodeRow>, sqlx::Error> {
    sqlx::query_as::<_, ProjectInviteCodeRow>(
        "SELECT id, project_id, code_hash, created_by_key_id, role, created_at, expires_at,
                redeemed_by_key_id, attempts
         FROM project_invite_codes WHERE code_hash = $1",
    )
    .bind(code_hash)
    .fetch_optional(conn)
    .await
}

/// Atomically claim an invite code for redemption by a key; returns false
/// when the code is already redeemed, expired, or attempt-limited (5
/// attempts, pairing-code pattern). The expiry and attempt checks live in
/// the UPDATE so redemption is race-free.
pub async fn claim_project_invite_code(
    conn: &mut PgConnection,
    id: Uuid,
    redeemed_by_key_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE project_invite_codes SET redeemed_by_key_id = $2
         WHERE id = $1 AND redeemed_by_key_id IS NULL
           AND expires_at > now() AND attempts < 5",
    )
    .bind(id)
    .bind(redeemed_by_key_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Record a failed redemption attempt; returns the new attempt count.
pub async fn record_invite_failure(conn: &mut PgConnection, id: Uuid) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar::<_, i32>(
        "UPDATE project_invite_codes SET attempts = attempts + 1
         WHERE id = $1 RETURNING attempts",
    )
    .bind(id)
    .fetch_one(conn)
    .await
}

/// Set a user's display name (used for change attribution snapshots).
/// Returns true when the user exists.
pub async fn set_user_display_name(
    conn: &mut PgConnection,
    user_id: Uuid,
    display_name: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE users SET display_name = $2 WHERE id = $1")
        .bind(user_id)
        .bind(display_name)
        .execute(conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Find a user's display name.
pub async fn find_user_display_name(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>("SELECT display_name FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(conn)
        .await
}

/// A row of `project_changes` (the append-only change log).
#[derive(Debug, FromRow)]
pub struct ProjectChangeRow {
    pub seq: i64,
    pub id: Uuid,
    pub project_id: Uuid,
    pub record_id: Uuid,
    pub record_type: String,
    pub field: Option<String>,
    pub revision: i32,
    pub author_key_id: Uuid,
    pub author_display_name: String,
    pub client_timestamp: DateTime<Utc>,
    pub schema_version: i32,
    pub payload: serde_json::Value,
    pub tombstone: bool,
    /// M5 resolution marker (OQ-12): NULL = ordinary change, 'overwrite' =
    /// stored via the resolution path (push marker, OQ-9).
    pub resolution: Option<String>,
    /// H8: Hub-stamped on accepted photo tombstones from the project's
    /// propagate_file_deletion value at accept time; false otherwise.
    pub delete_files: bool,
    pub created_at: DateTime<Utc>,
}

/// A new change record to append to a project's log (M4 design §3).
#[derive(Debug, Clone)]
pub struct NewProjectChange {
    pub id: Uuid,
    pub project_id: Uuid,
    pub record_id: Uuid,
    pub record_type: String,
    pub field: Option<String>,
    pub revision: i32,
    pub author_key_id: Uuid,
    pub author_display_name: String,
    pub client_timestamp: DateTime<Utc>,
    pub schema_version: i32,
    pub payload: serde_json::Value,
    pub tombstone: bool,
    /// M5 resolution marker; None for ordinary changes.
    pub resolution: Option<String>,
    /// H8: Hub-stamped delete_files flag (photo tombstones only).
    pub delete_files: bool,
}

/// Append a change record; returns the Hub-assigned sequence number, or
/// `None` when a change with the same client-generated id already exists
/// (idempotent push dedup, M4 design §3).
pub async fn insert_project_change(
    conn: &mut PgConnection,
    change: &NewProjectChange,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        "INSERT INTO project_changes
             (id, project_id, record_id, record_type, field, revision, author_key_id,
              author_display_name, client_timestamp, schema_version, payload, tombstone,
              resolution, delete_files)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         ON CONFLICT (id) DO NOTHING
         RETURNING seq",
    )
    .bind(change.id)
    .bind(change.project_id)
    .bind(change.record_id)
    .bind(change.record_type.as_str())
    .bind(change.field.as_deref())
    .bind(change.revision)
    .bind(change.author_key_id)
    .bind(change.author_display_name.as_str())
    .bind(change.client_timestamp)
    .bind(change.schema_version)
    .bind(&change.payload)
    .bind(change.tombstone)
    .bind(change.resolution.as_deref())
    .bind(change.delete_files)
    .fetch_optional(conn)
    .await
}

/// List change records with `seq > since` in delivery (seq) order, up to
/// `limit` (M4 design §3 pull).
pub async fn list_project_changes_since(
    conn: &mut PgConnection,
    project_id: Uuid,
    since: i64,
    limit: i64,
) -> Result<Vec<ProjectChangeRow>, sqlx::Error> {
    sqlx::query_as::<_, ProjectChangeRow>(
        "SELECT seq, id, project_id, record_id, record_type, field, revision,
                author_key_id, author_display_name, client_timestamp, schema_version,
                payload, tombstone, resolution, delete_files, created_at
         FROM project_changes
         WHERE project_id = $1 AND seq > $2
         ORDER BY seq
         LIMIT $3",
    )
    .bind(project_id)
    .bind(since)
    .bind(limit)
    .fetch_all(conn)
    .await
}

/// Find the newest server change to the same (record, field) since the
/// client's base cursor, excluding the given change id — the conflict
/// lookup for field-level conflict detection (M4 design §3). `field`
/// `NULL` scopes record-level changes; `IS NOT DISTINCT FROM` makes NULL
/// compare equal to NULL.
pub async fn find_conflicting_change(
    conn: &mut PgConnection,
    project_id: Uuid,
    record_id: Uuid,
    field: Option<&str>,
    since: i64,
    exclude_change_id: Uuid,
) -> Result<Option<ProjectChangeRow>, sqlx::Error> {
    sqlx::query_as::<_, ProjectChangeRow>(
        "SELECT seq, id, project_id, record_id, record_type, field, revision,
                author_key_id, author_display_name, client_timestamp, schema_version,
                payload, tombstone, resolution, delete_files, created_at
         FROM project_changes
         WHERE project_id = $1 AND record_id = $2
           AND field IS NOT DISTINCT FROM $3
           AND seq > $4 AND id <> $5
         ORDER BY seq DESC
         LIMIT 1",
    )
    .bind(project_id)
    .bind(record_id)
    .bind(field)
    .bind(since)
    .bind(exclude_change_id)
    .fetch_optional(conn)
    .await
}

/// The project's current change-log cursor: the highest seq, or 0 when the
/// log is empty.
pub async fn max_project_change_seq(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(MAX(seq), 0) FROM project_changes WHERE project_id = $1",
    )
    .bind(project_id)
    .fetch_one(conn)
    .await
}

/// Find a change record by its globally unique client-generated id (the
/// idempotent-push dedup pre-check; mirrors the UNIQUE constraint on id).
pub async fn find_project_change_by_id(
    conn: &mut PgConnection,
    change_id: Uuid,
) -> Result<Option<ProjectChangeRow>, sqlx::Error> {
    sqlx::query_as::<_, ProjectChangeRow>(
        "SELECT seq, id, project_id, record_id, record_type, field, revision,
                author_key_id, author_display_name, client_timestamp, schema_version,
                payload, tombstone, resolution, delete_files, created_at
         FROM project_changes WHERE id = $1",
    )
    .bind(change_id)
    .fetch_optional(conn)
    .await
}

/// A row of `file_requests` (store-and-forward, M4 design §4).
#[derive(Debug, FromRow)]
pub struct FileRequestRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub record_id: Uuid,
    pub file_kind: String,
    pub requested_by_key_id: Uuid,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub ready_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
}

/// Create a file request (status `pending`); returns the request id.
pub async fn create_file_request(
    conn: &mut PgConnection,
    project_id: Uuid,
    record_id: Uuid,
    file_kind: &str,
    requested_by_key_id: Uuid,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO file_requests (project_id, record_id, file_kind, requested_by_key_id)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(project_id)
    .bind(record_id)
    .bind(file_kind)
    .bind(requested_by_key_id)
    .fetch_one(conn)
    .await
}

/// Find one file request by id.
pub async fn find_file_request(
    conn: &mut PgConnection,
    request_id: Uuid,
) -> Result<Option<FileRequestRow>, sqlx::Error> {
    sqlx::query_as::<_, FileRequestRow>(
        "SELECT id, project_id, record_id, file_kind, requested_by_key_id, status,
                created_at, ready_at, delivered_at
         FROM file_requests WHERE id = $1",
    )
    .bind(request_id)
    .fetch_optional(conn)
    .await
}

/// List a project's pending file requests (surfaced to syncing members in
/// the pull response, M4 design §3–§4).
pub async fn list_pending_file_requests(
    conn: &mut PgConnection,
    project_id: Uuid,
) -> Result<Vec<FileRequestRow>, sqlx::Error> {
    sqlx::query_as::<_, FileRequestRow>(
        "SELECT id, project_id, record_id, file_kind, requested_by_key_id, status,
                created_at, ready_at, delivered_at
         FROM file_requests
         WHERE project_id = $1 AND status = 'pending'
         ORDER BY created_at",
    )
    .bind(project_id)
    .fetch_all(conn)
    .await
}

/// Mark a pending file request ready (a holder uploaded the file); returns
/// true when the transition happened.
pub async fn mark_file_request_ready(
    conn: &mut PgConnection,
    request_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE file_requests SET status = 'ready', ready_at = now()
         WHERE id = $1 AND status = 'pending'",
    )
    .bind(request_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Mark a ready file request delivered (the requester downloaded the file);
/// returns true when the transition happened.
pub async fn mark_file_request_delivered(
    conn: &mut PgConnection,
    request_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE file_requests SET status = 'delivered', delivered_at = now()
         WHERE id = $1 AND status = 'ready'",
    )
    .bind(request_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Cancel a pending or ready file request; returns true when the transition
/// happened.
pub async fn cancel_file_request(
    conn: &mut PgConnection,
    request_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE file_requests SET status = 'cancelled'
         WHERE id = $1 AND status IN ('pending', 'ready')",
    )
    .bind(request_id)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// List file requests stale beyond `older_than`: pending requests, or ready
/// requests never downloaded (aged by `ready_at`), whose relay copies should
/// be purged by housekeeping (M4 design §4).
pub async fn list_stale_file_requests(
    conn: &mut PgConnection,
    older_than: DateTime<Utc>,
) -> Result<Vec<FileRequestRow>, sqlx::Error> {
    sqlx::query_as::<_, FileRequestRow>(
        "SELECT id, project_id, record_id, file_kind, requested_by_key_id, status,
                created_at, ready_at, delivered_at
         FROM file_requests
         WHERE status IN ('pending', 'ready')
           AND COALESCE(ready_at, created_at) < $1
         ORDER BY created_at",
    )
    .bind(older_than)
    .fetch_all(conn)
    .await
}
