//! Integration tests for the identity workflows against real PostgreSQL
//! (dev container or the CI service; `DATABASE_URL` must be set).

use lumenark_hub_db as db;
use lumenark_hub_identity::{
    IdentityError, create_pairing_code, enroll, list_keys, recover, redeem_pairing_code,
    revoke_key, verify_signature,
};
use sqlx::PgPool;
use uuid::Uuid;

const KEY_A: [u8; 32] = [1u8; 32];
const KEY_B: [u8; 32] = [2u8; 32];
const KEY_C: [u8; 32] = [3u8; 32];

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn enroll_creates_owner_and_one_time_recovery_code(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, &KEY_A, "owner-device").await.unwrap();
    assert_eq!(enrollment.recovery_code.len(), 26);
    assert_eq!(db::count_users(&mut conn).await.unwrap(), 1);

    let keys = list_keys(&mut conn, enrollment.key_id).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].public_key, KEY_A.to_vec());
    assert_eq!(keys[0].algorithm, "ed25519-v1");

    // Enrollment closes after the first owner (identity spec).
    let err = enroll(&mut conn, &KEY_B, "second").await.unwrap_err();
    assert!(matches!(err, IdentityError::AlreadyEnrolled));

    assert_eq!(
        db::count_audit_actions(&mut conn, "enroll").await.unwrap(),
        1
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn pairing_flow_and_single_use(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, &KEY_A, "owner").await.unwrap();

    let code = create_pairing_code(&mut conn, enrollment.key_id)
        .await
        .unwrap();
    assert_eq!(code.len(), 20);

    let new_key = redeem_pairing_code(&mut conn, &code, &KEY_B, "paired-device")
        .await
        .unwrap();
    let keys = list_keys(&mut conn, enrollment.key_id).await.unwrap();
    assert_eq!(keys.len(), 2);

    // The code is single-use.
    let err = redeem_pairing_code(&mut conn, &code, &KEY_C, "again")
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
    let enrollment = enroll(&mut conn, &KEY_A, "owner").await.unwrap();
    let code = create_pairing_code(&mut conn, enrollment.key_id)
        .await
        .unwrap();

    let err = redeem_pairing_code(&mut conn, "AAAAAAAAAAAAAAAAAAAA", &KEY_B, "x")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::InvalidPairingCode));

    sqlx::query("UPDATE pairing_codes SET expires_at = now() - interval '1 minute'")
        .execute(&mut *conn)
        .await
        .unwrap();
    let err = redeem_pairing_code(&mut conn, &code, &KEY_B, "x")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::PairingCodeExpired));
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn recovery_revokes_old_keys_and_is_single_use(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, &KEY_A, "owner").await.unwrap();
    let code = create_pairing_code(&mut conn, enrollment.key_id)
        .await
        .unwrap();
    let paired = redeem_pairing_code(&mut conn, &code, &KEY_B, "paired")
        .await
        .unwrap();

    let new_key = recover(&mut conn, &enrollment.recovery_code, &KEY_C, "new-device")
        .await
        .unwrap();
    let keys = list_keys(&mut conn, new_key).await.unwrap();
    assert_eq!(keys.len(), 3);
    assert_eq!(keys.iter().filter(|k| k.revoked_at.is_some()).count(), 2);
    assert_eq!(keys.iter().filter(|k| k.revoked_at.is_none()).count(), 1);

    // Old keys are revoked: they can no longer act.
    let err = list_keys(&mut conn, enrollment.key_id).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyRevoked));
    let err = list_keys(&mut conn, paired).await.unwrap_err();
    assert!(matches!(err, IdentityError::KeyRevoked));

    // The recovery code is single-use.
    let err = recover(&mut conn, &enrollment.recovery_code, &KEY_A, "again")
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::InvalidRecoveryCode));

    assert_eq!(
        db::count_audit_actions(&mut conn, "recover").await.unwrap(),
        1
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn revoke_rejects_unknown_keys(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let enrollment = enroll(&mut conn, &KEY_A, "owner").await.unwrap();
    let err = revoke_key(&mut conn, enrollment.key_id, Uuid::new_v4())
        .await
        .unwrap_err();
    assert!(matches!(err, IdentityError::KeyNotFound));
}

#[test]
fn signature_verification_accepts_valid_and_rejects_tampered() {
    use ed25519_dalek::{Signer, SigningKey};

    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    let signing = SigningKey::from_bytes(&secret);
    let message = b"ed25519-v1\nGET\n/api/v1/keys\n1700000000\nabc123\n";
    let signature = signing.sign(message);
    let public = signing.verifying_key().to_bytes();

    assert!(verify_signature(&public, message, &signature.to_bytes()).unwrap());

    let mut tampered = *message;
    tampered[0] = b'X';
    assert!(!verify_signature(&public, &tampered, &signature.to_bytes()).unwrap());

    // Wrong signature length is an error, not a panic.
    assert!(verify_signature(&public, message, &[0u8; 10]).is_err());
    // Wrong public key length is an error, not a panic.
    assert!(verify_signature(&[0u8; 16], message, &signature.to_bytes()).is_err());
}
