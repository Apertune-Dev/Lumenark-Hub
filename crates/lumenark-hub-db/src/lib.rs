//! PostgreSQL access for Lumenark Hub: pool, append-only migrations, and
//! queries (M1 design §3). Queries are runtime-checked (`query`/`query_as`)
//! with integration tests against a real PostgreSQL; compile-time-checked
//! macros (`query!`) can be adopted later via sqlx offline mode.

use chrono::{DateTime, Utc};
use sqlx::postgres::PgPoolOptions;
use sqlx::{FromRow, PgPool};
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

/// Number of users — enrollment is open only while this is zero
/// (identity spec, owner enrollment).
pub async fn count_users(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await
}

/// Create a user and return its id.
pub async fn create_user(pool: &PgPool) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>("INSERT INTO users DEFAULT VALUES RETURNING id")
        .fetch_one(pool)
        .await
}

/// Register a device key for a user; returns the new key id.
pub async fn add_device_key(
    pool: &PgPool,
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
    .fetch_one(pool)
    .await
}

/// List a user's device keys, oldest first.
pub async fn list_device_keys(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<DeviceKeyRow>, sqlx::Error> {
    sqlx::query_as::<_, DeviceKeyRow>(
        "SELECT id, user_id, public_key, label, algorithm, created_at, revoked_at
         FROM device_keys WHERE user_id = $1 ORDER BY created_at",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

/// Find one device key by id.
pub async fn find_device_key(
    pool: &PgPool,
    key_id: Uuid,
) -> Result<Option<DeviceKeyRow>, sqlx::Error> {
    sqlx::query_as::<_, DeviceKeyRow>(
        "SELECT id, user_id, public_key, label, algorithm, created_at, revoked_at
         FROM device_keys WHERE id = $1",
    )
    .bind(key_id)
    .fetch_optional(pool)
    .await
}

/// Revoke a device key (sets `revoked_at`); returns whether a row was updated.
pub async fn revoke_device_key(pool: &PgPool, key_id: Uuid) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE device_keys SET revoked_at = now()
         WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(key_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}
