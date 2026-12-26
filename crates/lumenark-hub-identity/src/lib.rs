//! Identity workflows: enrollment, pairing, recovery, revocation, and
//! signature verification (M1 design §5–§7). Multi-step workflows run in
//! transactions; the HTTP layer (API slice) maps these errors to status codes.

use chrono::{Duration, Utc};
use ed25519_dalek::{Signature, VerifyingKey};
use lumenark_hub_core::{Algorithm, crockford, sha256_bytes};
use lumenark_hub_db as db;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const PAIRING_CODE_BYTES: usize = 12; // 96 bits -> 20 Crockford characters
const RECOVERY_CODE_BYTES: usize = 16; // 128 bits -> 26 Crockford characters
const PAIRING_CODE_TTL_MINUTES: i64 = 10;
const MAX_PAIRING_ATTEMPTS: i32 = 5;

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("an owner is already enrolled")]
    AlreadyEnrolled,
    #[error("invalid pairing code")]
    InvalidPairingCode,
    #[error("pairing code expired")]
    PairingCodeExpired,
    #[error("too many pairing attempts")]
    TooManyAttempts,
    #[error("invalid recovery code")]
    InvalidRecoveryCode,
    #[error("device key not found")]
    KeyNotFound,
    #[error("device key is revoked")]
    KeyRevoked,
    #[error("action forbidden for this key")]
    Forbidden,
    #[error("invalid public key")]
    InvalidPublicKey,
    #[error("invalid signature")]
    InvalidSignature,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Result of a successful enrollment (design §5).
#[derive(Debug)]
pub struct Enrollment {
    pub user_id: Uuid,
    pub key_id: Uuid,
    /// Plaintext recovery code, returned exactly once (design §7).
    pub recovery_code: String,
}

/// Generate a Crockford base32 code from `N` secure random bytes.
fn generate_code<const N: usize>() -> String {
    let mut bytes = [0u8; N];
    rand::fill(&mut bytes);
    crockford::encode(&bytes)
}

fn code_hash(code: &str) -> [u8; 32] {
    sha256_bytes(code.as_bytes())
}

/// Look up a device key that exists and is not revoked.
/// Load a device key that exists and is not revoked. Public so the API
/// layer can guard endpoints (e.g. the audit endpoint).
pub async fn require_active_key(
    conn: &mut PgConnection,
    key_id: Uuid,
) -> Result<db::DeviceKeyRow, IdentityError> {
    let row = db::find_device_key(conn, key_id)
        .await?
        .ok_or(IdentityError::KeyNotFound)?;
    if row.revoked_at.is_some() {
        return Err(IdentityError::KeyRevoked);
    }
    Ok(row)
}

fn check_public_key(public_key: &[u8]) -> Result<(), IdentityError> {
    if public_key.len() != 32 {
        return Err(IdentityError::InvalidPublicKey);
    }
    Ok(())
}

/// Enroll the first owner. Open only while no user exists (design §5);
/// returns the one-time recovery code (design §7).
pub async fn enroll(
    conn: &mut PgConnection,
    public_key: &[u8],
    label: &str,
) -> Result<Enrollment, IdentityError> {
    check_public_key(public_key)?;
    let mut tx = conn.begin().await?;
    if db::count_users(&mut tx).await? != 0 {
        return Err(IdentityError::AlreadyEnrolled);
    }
    let user_id = db::create_user(&mut tx).await?;
    let key_id = db::add_device_key(
        &mut tx,
        user_id,
        public_key,
        label,
        Algorithm::Ed25519V1.as_str(),
    )
    .await?;
    let recovery_code = generate_code::<RECOVERY_CODE_BYTES>();
    db::insert_recovery_code(&mut tx, user_id, &code_hash(&recovery_code)).await?;
    db::record_audit(&mut tx, None, "enroll", Some(user_id)).await?;
    tx.commit().await?;
    Ok(Enrollment {
        user_id,
        key_id,
        recovery_code,
    })
}

/// Create a single-use pairing code for the actor's user (design §6).
pub async fn create_pairing_code(
    conn: &mut PgConnection,
    actor_key_id: Uuid,
) -> Result<String, IdentityError> {
    let key = require_active_key(conn, actor_key_id).await?;
    let code = generate_code::<PAIRING_CODE_BYTES>();
    let expires_at = Utc::now() + Duration::minutes(PAIRING_CODE_TTL_MINUTES);
    let mut tx = conn.begin().await?;
    db::insert_pairing_code(&mut tx, key.user_id, &code_hash(&code), expires_at).await?;
    db::record_audit(
        &mut tx,
        Some(actor_key_id),
        "pairing_code_created",
        Some(key.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(code)
}

/// Redeem a pairing code, registering a new device key for the same user.
/// The code is claimed atomically; failures on an existing code count toward
/// the attempt limit (design §6).
pub async fn redeem_pairing_code(
    conn: &mut PgConnection,
    code: &str,
    public_key: &[u8],
    label: &str,
) -> Result<Uuid, IdentityError> {
    check_public_key(public_key)?;
    let mut tx = conn.begin().await?;
    let row = db::find_pairing_code(&mut tx, &code_hash(code))
        .await?
        .ok_or(IdentityError::InvalidPairingCode)?;
    if row.attempts >= MAX_PAIRING_ATTEMPTS {
        return Err(IdentityError::TooManyAttempts);
    }
    if row.used_at.is_some() {
        return Err(IdentityError::InvalidPairingCode);
    }
    if row.expires_at <= Utc::now() {
        db::record_pairing_failure(&mut tx, row.id).await?;
        tx.commit().await?;
        return Err(IdentityError::PairingCodeExpired);
    }
    if !db::claim_pairing_code(&mut tx, row.id).await? {
        return Err(IdentityError::InvalidPairingCode);
    }
    let key_id = db::add_device_key(
        &mut tx,
        row.user_id,
        public_key,
        label,
        Algorithm::Ed25519V1.as_str(),
    )
    .await?;
    db::record_audit(&mut tx, Some(key_id), "pair", Some(row.user_id)).await?;
    tx.commit().await?;
    Ok(key_id)
}

/// List the device keys of the actor's user (design §5).
pub async fn list_keys(
    conn: &mut PgConnection,
    actor_key_id: Uuid,
) -> Result<Vec<db::DeviceKeyRow>, IdentityError> {
    let key = require_active_key(conn, actor_key_id).await?;
    Ok(db::list_device_keys(conn, key.user_id).await?)
}

/// Revoke a device key of the actor's user, effective immediately (design §6).
/// Revoking the last active key is allowed but forces the recovery flow.
pub async fn revoke_key(
    conn: &mut PgConnection,
    actor_key_id: Uuid,
    target_key_id: Uuid,
) -> Result<bool, IdentityError> {
    let actor = require_active_key(conn, actor_key_id).await?;
    let target = db::find_device_key(conn, target_key_id)
        .await?
        .ok_or(IdentityError::KeyNotFound)?;
    if target.user_id != actor.user_id {
        return Err(IdentityError::Forbidden);
    }
    let mut tx = conn.begin().await?;
    let revoked = db::revoke_device_key(&mut tx, target_key_id).await?;
    if revoked {
        db::record_audit(
            &mut tx,
            Some(actor_key_id),
            "key_revoked",
            Some(target_key_id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(revoked)
}

/// Recover from lost keys: redeem the one-time recovery code, revoke all
/// existing keys, and register a new owner key (design §7).
pub async fn recover(
    conn: &mut PgConnection,
    code: &str,
    new_public_key: &[u8],
    label: &str,
) -> Result<Uuid, IdentityError> {
    check_public_key(new_public_key)?;
    let mut tx = conn.begin().await?;
    let row = db::find_active_recovery_code(&mut tx, &code_hash(code))
        .await?
        .ok_or(IdentityError::InvalidRecoveryCode)?;
    db::mark_recovery_code_used(&mut tx, row.id).await?;
    db::revoke_all_keys_of_user(&mut tx, row.user_id).await?;
    let key_id = db::add_device_key(
        &mut tx,
        row.user_id,
        new_public_key,
        label,
        Algorithm::Ed25519V1.as_str(),
    )
    .await?;
    db::record_audit(&mut tx, Some(key_id), "recover", Some(row.user_id)).await?;
    tx.commit().await?;
    Ok(key_id)
}

/// Verify an ed25519-v1 signature over a canonical string (design §4).
/// Returns Ok(false) for a well-formed but non-matching signature, and Err
/// for malformed keys or signatures.
pub fn verify_signature(
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<bool, IdentityError> {
    let key_bytes: &[u8; 32] = public_key
        .try_into()
        .map_err(|_| IdentityError::InvalidPublicKey)?;
    let verifying_key =
        VerifyingKey::from_bytes(key_bytes).map_err(|_| IdentityError::InvalidPublicKey)?;
    let sig_bytes: &[u8; 64] = signature
        .try_into()
        .map_err(|_| IdentityError::InvalidSignature)?;
    // ed25519 3.x `from_bytes` is infallible; canonical-scalar validation
    // happens in `verify_strict` below.
    let sig = Signature::from_bytes(sig_bytes);
    Ok(verifying_key.verify_strict(message, &sig).is_ok())
}
