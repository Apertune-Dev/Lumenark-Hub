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
#[derive(Debug, FromRow)]
pub struct DeviceKeyRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub public_key: Vec<u8>,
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
        "SELECT id, user_id, public_key, label, algorithm, created_at, revoked_at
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
        "SELECT id, user_id, public_key, label, algorithm, created_at, revoked_at
         FROM device_keys WHERE id = $1",
    )
    .bind(key_id)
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
