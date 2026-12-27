//! Integration tests for the database layer, run against a real PostgreSQL
//! (dev container or the CI service; `DATABASE_URL` must be set).

use lumenark_hub_db::{
    add_device_key, count_users, create_user, find_device_key, list_device_keys, migrate,
    revoke_device_key,
};
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn fresh_database_migrates_and_stores_keys(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    assert_eq!(count_users(&mut conn).await.unwrap(), 0);

    let user = create_user(&mut conn).await.unwrap();
    assert_eq!(count_users(&mut conn).await.unwrap(), 1);

    let key = add_device_key(&mut conn, user, &[7u8; 32], "test-device", "ed25519-v1")
        .await
        .unwrap();

    let keys = list_device_keys(&mut conn, user).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].id, key);
    assert_eq!(keys[0].user_id, user);
    assert_eq!(keys[0].public_key, Some(vec![7u8; 32]));
    assert!(keys[0].key_hash.is_none());
    assert_eq!(keys[0].label, "test-device");
    assert_eq!(keys[0].algorithm, "ed25519-v1");
    assert!(keys[0].revoked_at.is_none());

    let found = find_device_key(&mut conn, key).await.unwrap().unwrap();
    assert_eq!(found.id, key);

    assert!(revoke_device_key(&mut conn, key).await.unwrap());
    let revoked = find_device_key(&mut conn, key).await.unwrap().unwrap();
    assert!(revoked.revoked_at.is_some());
    // Revoking twice updates nothing.
    assert!(!revoke_device_key(&mut conn, key).await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn newer_schema_is_refused(pool: PgPool) {
    // Simulate a database migrated by a newer Hub: a version row beyond ours.
    sqlx::query(
        "INSERT INTO _sqlx_migrations
         (version, description, installed_on, success, checksum, execution_time)
         VALUES (9999999999, 'future', now(), true, $1, 0)",
    )
    .bind(vec![0u8; 32])
    .execute(&pool)
    .await
    .unwrap();

    let err = migrate(&pool).await.unwrap_err();
    let message = format!("{err:?}");
    assert!(
        message.contains("Version"),
        "expected a version error, got: {message}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn bearer_keys_register_and_lookup_by_hash(pool: PgPool) {
    // M3.5 slice 1: additive db layer for bearer API keys (design §4).
    use lumenark_hub_db::{add_device_key_with_hash, find_device_key_by_hash};
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();

    let hash = [42u8; 32];
    let key = add_device_key_with_hash(&mut conn, user, &hash, "bearer-device", "bearer-v1")
        .await
        .unwrap();

    // Lookup by hash returns the auth row; public_key stays NULL.
    let found = find_device_key_by_hash(&mut conn, &hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, key);
    assert_eq!(found.user_id, user);
    assert_eq!(found.label, "bearer-device");
    assert_eq!(found.algorithm, "bearer-v1");
    assert!(found.revoked_at.is_none());
    let public_key: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT public_key FROM device_keys WHERE id = $1")
            .bind(key)
            .fetch_one(&mut *conn)
            .await
            .unwrap();
    assert!(public_key.is_none(), "bearer rows have no public_key");

    // Unknown hash finds nothing.
    assert!(
        find_device_key_by_hash(&mut conn, &[99u8; 32])
            .await
            .unwrap()
            .is_none()
    );

    // The hash is unique: a second key with the same hash is refused.
    let dup = add_device_key_with_hash(&mut conn, user, &hash, "dup", "bearer-v1").await;
    assert!(
        dup.is_err(),
        "duplicate key_hash must violate the unique index"
    );

    // Signing-era rows (public_key set, key_hash NULL) are untouched and
    // cannot be found by hash lookup.
    let old_key = add_device_key(&mut conn, user, &[7u8; 32], "old", "ed25519-v1")
        .await
        .unwrap();
    let old = find_device_key(&mut conn, old_key).await.unwrap().unwrap();
    assert_eq!(old.public_key, Some(vec![7u8; 32]));
    let old_hash: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT key_hash FROM device_keys WHERE id = $1")
            .bind(old_key)
            .fetch_one(&mut *conn)
            .await
            .unwrap();
    assert!(old_hash.is_none(), "signing-era rows have no key_hash");
}
