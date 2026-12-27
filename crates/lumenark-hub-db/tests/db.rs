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
    assert_eq!(keys[0].public_key, vec![7u8; 32]);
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
