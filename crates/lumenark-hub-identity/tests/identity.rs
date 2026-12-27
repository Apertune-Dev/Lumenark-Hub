//! Integration tests for the identity workflows against real PostgreSQL
//! (dev container or the CI service; `DATABASE_URL` must be set).
//! M3.5/ADR-012: bearer API keys replace ed25519 signing.
#![allow(clippy::unwrap_used)]

use lumenark_hub_core::{from_hex, sha256_bytes};
use lumenark_hub_db as db;
use lumenark_hub_identity::{
    IdentityError, authenticate, create_pairing_code, enroll, list_keys, recover,
    redeem_pairing_code, revoke_key,
};
use sqlx::PgPool;
use uuid::Uuid;

/// Deterministic 64-hex-char API keys (32 bytes each).
const KEY_A: &str = "0101010101010101010101010101010101010101010101010101010101010101";
const KEY_B: &str = "0202020202020202020202020202020202020202020202020202020202020202";
const KEY_C: &str = "0303030303030303030303030303030303030303030303030303030303030303";
const KEY_D: &str = "0404040404040404040404040404040404040404040404040404040404040404";

fn key_hash(api_key: &str) -> Vec<u8> {
    sha256_bytes(&from_hex(api_key).unwrap()).to_vec()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn enroll_creates_owner_and_one_time_recovery_code(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, KEY_A, "owner-device").await.unwrap();
    assert_eq!(enrollment.recovery_code.len(), 26);
    assert_eq!(db::count_users(&mut conn).await.unwrap(), 1);

    let keys = list_keys(&mut conn, enrollment.key_id).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(
        keys[0].key_hash.as_deref(),
        Some(key_hash(KEY_A).as_slice())
    );
    assert!(
        keys[0].public_key.is_none(),
        "bearer keys store no public key"
    );
    assert_eq!(keys[0].algorithm, "bearer-v1");

    // Enrollment closes after the first owner (identity spec).
    let err = enroll(&mut conn, KEY_B, "second").await.unwrap_err();
    assert!(matches!(err, IdentityError::AlreadyEnrolled));

    assert_eq!(
        db::count_audit_actions(&mut conn, "enroll").await.unwrap(),
        1
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn pairing_flow_and_single_use(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, KEY_A, "owner").await.unwrap();

    let code = create_pairing_code(&mut conn, enrollment.key_id)
        .await
        .unwrap();
    assert_eq!(code.len(), 20);

    let new_key = redeem_pairing_code(&mut conn, &code, KEY_B, "paired-device")
        .await
        .unwrap();
    let keys = list_keys(&mut conn, enrollment.key_id).await.unwrap();
    assert_eq!(keys.len(), 2);

    // The code is single-use.
    let err = redeem_pairing_code(&mut conn, &code, KEY_C, "again")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::InvalidPairingCode));

    // A revoked key cannot create pairing codes.
    revoke_key(&mut conn, enrollment.key_id, new_key)
        .await
        .unwrap();
    let err = create_pairing_code(&mut conn, new_key).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyRevoked));

    assert_eq!(
        db::count_audit_actions(&mut conn, "pairing_code_created")
            .await
            .unwrap(),
        1
    );
    assert_eq!(db::count_audit_actions(&mut conn, "pair").await.unwrap(), 1);
    assert_eq!(
        db::count_audit_actions(&mut conn, "key_revoked")
            .await
            .unwrap(),
        1
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn wrong_and_expired_codes_are_rejected(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, KEY_A, "owner").await.unwrap();
    let code = create_pairing_code(&mut conn, enrollment.key_id)
        .await
        .unwrap();

    let err = redeem_pairing_code(&mut conn, "AAAAAAAAAAAAAAAAAAAA", KEY_B, "x")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::InvalidPairingCode));

    sqlx::query("UPDATE pairing_codes SET expires_at = now() - interval '1 minute'")
        .execute(&mut *conn)
        .await
        .unwrap();
    let err = redeem_pairing_code(&mut conn, &code, KEY_B, "x")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::PairingCodeExpired));
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn recovery_revokes_old_keys_and_is_single_use(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, KEY_A, "owner").await.unwrap();
    let code = create_pairing_code(&mut conn, enrollment.key_id)
        .await
        .unwrap();
    let paired = redeem_pairing_code(&mut conn, &code, KEY_B, "paired")
        .await
        .unwrap();

    // H7: recover returns the new key id AND a fresh recovery code.
    let recovery = recover(&mut conn, &enrollment.recovery_code, KEY_C, "new-device")
        .await
        .unwrap();
    let new_key = recovery.key_id;
    let keys = list_keys(&mut conn, new_key).await.unwrap();
    assert_eq!(keys.len(), 3);
    assert_eq!(keys.iter().filter(|k| k.revoked_at.is_some()).count(), 2);
    assert_eq!(keys.iter().filter(|k| k.revoked_at.is_none()).count(), 1);

    // Old keys are revoked: they can no longer act.
    let err = list_keys(&mut conn, enrollment.key_id).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyRevoked));
    let err = list_keys(&mut conn, paired).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyRevoked));

    // The redeemed recovery code is single-use.
    let err = recover(&mut conn, &enrollment.recovery_code, KEY_A, "again")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::InvalidRecoveryCode));

    // H7: the NEW code returned by the first recovery works, so a second
    // loss of all keys does not lock the owner out permanently. (A fresh
    // key is needed: revoked keys keep their hash, which is unique.)
    let second = recover(&mut conn, &recovery.recovery_code, KEY_D, "second-loss")
        .await
        .unwrap();
    assert_ne!(second.key_id, new_key);
    let keys = list_keys(&mut conn, second.key_id).await.unwrap();
    assert_eq!(keys.iter().filter(|k| k.revoked_at.is_none()).count(), 1);

    assert_eq!(
        db::count_audit_actions(&mut conn, "recover").await.unwrap(),
        2
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn revoke_rejects_unknown_keys(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, KEY_A, "owner").await.unwrap();
    let err = revoke_key(&mut conn, enrollment.key_id, Uuid::new_v4())
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::KeyNotFound));
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn authenticate_accepts_valid_and_rejects_bad_keys(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, KEY_A, "owner").await.unwrap();

    // Valid key authenticates and returns the key row.
    let row = authenticate(&mut conn, KEY_A).await.unwrap();
    assert_eq!(row.id, enrollment.key_id);
    assert_eq!(row.algorithm, "bearer-v1");

    // Malformed key format.
    let err = authenticate(&mut conn, "not-a-key").await.unwrap_err();
    assert!(matches!(err, IdentityError::InvalidApiKey));
    let err = authenticate(&mut conn, "abcd").await.unwrap_err();
    assert!(matches!(err, IdentityError::InvalidApiKey));

    // Well-formed but unregistered key.
    let err = authenticate(&mut conn, KEY_B).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyNotFound));

    // Revoked key.
    revoke_key(&mut conn, enrollment.key_id, enrollment.key_id)
        .await
        .unwrap();
    let err = authenticate(&mut conn, KEY_A).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyRevoked));
}
