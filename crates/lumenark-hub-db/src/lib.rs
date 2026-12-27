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
}

/// List the most recent audit entries, newest first.
pub async fn list_audit(conn: &mut PgConnection, limit: i64) -> Result<Vec<AuditRow>, sqlx::Error> {
    sqlx::query_as::<_, AuditRow>(
        "SELECT id, actor_key_id, action, target, created_at
         FROM audit_log ORDER BY id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(conn)
    .await
}

/// Record a request nonce for replay protection; returns false if the nonce
/// was already seen for this key (design §4).
pub async fn record_nonce(
    conn: &mut PgConnection,
    key_id: Uuid,
    nonce: &str,
    expires_at: DateTime<Utc>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO auth_nonces (key_id, nonce, expires_at) VALUES ($1, $2, $3)
         ON CONFLICT (key_id, nonce) DO NOTHING",
    )
    .bind(key_id)
    .bind(nonce)
    .bind(expires_at)
    .execute(conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Delete expired nonces (periodic cleanup, design §4).
pub async fn cleanup_expired_nonces(conn: &mut PgConnection) -> Result<u64, sqlx::Error> {
    let result = sqlx::query("DELETE FROM auth_nonces WHERE expires_at < now()")
        .execute(conn)
        .await?;
    Ok(result.rows_affected())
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
