//! Identity workflows: enrollment, pairing, recovery, revocation, and
//! bearer API key authentication (M1 design §5–§7, M3.5/ADR-012). Multi-step
//! workflows run in transactions; the HTTP layer (API slice) maps these
//! errors to status codes.

use chrono::{Duration, Utc};
use lumenark_hub_core::{crockford, from_hex, sha256_bytes};
use lumenark_hub_db as db;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const PAIRING_CODE_BYTES: usize = 12; // 96 bits -> 20 Crockford characters
const RECOVERY_CODE_BYTES: usize = 16; // 128 bits -> 26 Crockford characters
const INVITE_CODE_BYTES: usize = 12; // 96 bits -> 20 Crockford characters
const PAIRING_CODE_TTL_MINUTES: i64 = 10;
const INVITE_CODE_TTL_MINUTES: i64 = 15; // M4 design §2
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
    #[error("invalid project invite code")]
    InvalidInviteCode,
    #[error("project invite code expired")]
    InviteCodeExpired,
    #[error("device key not found")]
    KeyNotFound,
    #[error("device key is revoked")]
    KeyRevoked,
    #[error("action forbidden for this key")]
    Forbidden,
    #[error("invalid API key")]
    InvalidApiKey,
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

/// Validate an API key: exactly 64 hex characters decoding to 32 bytes
/// (256 bits, M3.5 design §2). Returns the decoded key bytes.
pub fn check_api_key(api_key: &str) -> Result<[u8; 32], IdentityError> {
    let bytes = from_hex(api_key).ok_or(IdentityError::InvalidApiKey)?;
    bytes.try_into().map_err(|_| IdentityError::InvalidApiKey)
}

/// The stored credential for an API key: SHA-256 of the decoded key bytes.
fn api_key_hash(api_key: &[u8; 32]) -> [u8; 32] {
    sha256_bytes(api_key)
}

/// Enroll the first owner. Open only while no user exists (design §5);
/// returns the one-time recovery code (design §7).
pub async fn enroll(
    conn: &mut PgConnection,
    api_key: &str,
    label: &str,
) -> Result<Enrollment, IdentityError> {
    let key_bytes = check_api_key(api_key)?;
    let mut tx = conn.begin().await?;
    if db::count_users(&mut tx).await? != 0 {
        return Err(IdentityError::AlreadyEnrolled);
    }
    let user_id = db::create_user(&mut tx).await?;
    // The first enrolled user is the Hub owner (desktop-client-support
    // slice 2, H1); users created by invitation join are not.
    db::set_hub_owner(&mut tx, user_id, true).await?;
    let key_id = db::add_device_key_with_hash(
        &mut tx,
        user_id,
        &api_key_hash(&key_bytes),
        label,
        "bearer-v1",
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
    api_key: &str,
    label: &str,
) -> Result<Uuid, IdentityError> {
    let key_bytes = check_api_key(api_key)?;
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
    let key_id = db::add_device_key_with_hash(
        &mut tx,
        row.user_id,
        &api_key_hash(&key_bytes),
        label,
        "bearer-v1",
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

/// Result of a successful recovery (desktop-client-support slice 5, H7):
/// the new key id and a freshly generated recovery code, so recovering
/// twice in a row works.
#[derive(Debug)]
pub struct Recovery {
    pub key_id: Uuid,
    /// Plaintext recovery code, returned exactly once (design §7).
    pub recovery_code: String,
}

/// Recover from lost keys: redeem the one-time recovery code, revoke all
/// existing keys, register a new owner key, and — in the same transaction —
/// generate and store a NEW recovery code (H7), so a second loss of all
/// keys does not lock the owner out permanently.
pub async fn recover(
    conn: &mut PgConnection,
    code: &str,
    api_key: &str,
    label: &str,
) -> Result<Recovery, IdentityError> {
    let key_bytes = check_api_key(api_key)?;
    let mut tx = conn.begin().await?;
    let row = db::find_active_recovery_code(&mut tx, &code_hash(code))
        .await?
        .ok_or(IdentityError::InvalidRecoveryCode)?;
    db::mark_recovery_code_used(&mut tx, row.id).await?;
    db::revoke_all_keys_of_user(&mut tx, row.user_id).await?;
    let key_id = db::add_device_key_with_hash(
        &mut tx,
        row.user_id,
        &api_key_hash(&key_bytes),
        label,
        "bearer-v1",
    )
    .await?;
    // H7: issue the next recovery code in the same transaction.
    let recovery_code = generate_code::<RECOVERY_CODE_BYTES>();
    db::insert_recovery_code(&mut tx, row.user_id, &code_hash(&recovery_code)).await?;
    db::record_audit(&mut tx, Some(key_id), "recover", Some(row.user_id)).await?;
    tx.commit().await?;
    Ok(Recovery {
        key_id,
        recovery_code,
    })
}

/// Replace the active recovery code (desktop-client-support slice 5, H7).
/// Owner-only: the API layer guards Hub ownership before calling. All
/// active codes of the user are invalidated and a new one is created and
/// returned once. The code is never written to the audit log.
pub async fn rotate_recovery_code(
    conn: &mut PgConnection,
    actor_key_id: Uuid,
) -> Result<String, IdentityError> {
    let key = require_active_key(conn, actor_key_id).await?;
    let mut tx = conn.begin().await?;
    db::invalidate_recovery_codes_of_user(&mut tx, key.user_id).await?;
    let recovery_code = generate_code::<RECOVERY_CODE_BYTES>();
    db::insert_recovery_code(&mut tx, key.user_id, &code_hash(&recovery_code)).await?;
    db::record_audit(
        &mut tx,
        Some(actor_key_id),
        "recovery.rotated",
        Some(key.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(recovery_code)
}

/// Authenticate a bearer API key (M3.5 design §5): validate the format,
/// hash it, look the hash up, and reject revoked keys. Returns the key row
/// for the middleware to attach as the request's key id.
pub async fn authenticate(
    conn: &mut PgConnection,
    api_key: &str,
) -> Result<db::DeviceKeyAuthRow, IdentityError> {
    let key_bytes = check_api_key(api_key)?;
    let row = db::find_device_key_by_hash(conn, &api_key_hash(&key_bytes))
        .await?
        .ok_or(IdentityError::KeyNotFound)?;
    if row.revoked_at.is_some() {
        return Err(IdentityError::KeyRevoked);
    }
    Ok(row)
}

/// Create a single-use project invite code (M4 design §2, pairing-code
/// pattern). Project ownership is authorized by the API layer before this
/// is called; here the code mechanics run: generate, hash, store, audit.
/// `role` is the membership role the code grants (desktop-client-support
/// slice 3, H3).
pub async fn create_project_invite_code(
    conn: &mut PgConnection,
    actor_key_id: Uuid,
    project_id: Uuid,
    role: &str,
) -> Result<String, IdentityError> {
    require_active_key(conn, actor_key_id).await?;
    let code = generate_code::<INVITE_CODE_BYTES>();
    let expires_at = Utc::now() + Duration::minutes(INVITE_CODE_TTL_MINUTES);
    let mut tx = conn.begin().await?;
    db::insert_project_invite_code(
        &mut tx,
        project_id,
        &code_hash(&code),
        actor_key_id,
        role,
        expires_at,
    )
    .await?;
    db::record_audit(
        &mut tx,
        Some(actor_key_id),
        "project_invite_created",
        Some(project_id),
    )
    .await?;
    tx.commit().await?;
    Ok(code)
}

/// Result of a successful project invitation join (desktop-client-support
/// slice 2, H1): the new user's first device key and the project.
#[derive(Debug)]
pub struct JoinedProject {
    pub user_id: Uuid,
    pub key_id: Uuid,
    pub project_id: Uuid,
}

/// Join a project with an invite code as a NEW identity (desktop-client-
/// support slice 2, H1): validate the code like `redeem_project_invite_code`,
/// then — in one transaction — create the user and their first device key,
/// set the display name, claim the code, add the membership, and audit.
/// The code claim is atomic, so exactly one of two simultaneous joins with
/// one code succeeds (the loser's transaction rolls back, including the
/// newly created user and key). Clients that already hold a key use
/// `redeem_project_invite_code` instead.
pub async fn join_project_with_invite_code(
    conn: &mut PgConnection,
    code: &str,
    api_key: &str,
    label: &str,
    display_name: &str,
) -> Result<JoinedProject, IdentityError> {
    let key_bytes = check_api_key(api_key)?;
    let mut tx = conn.begin().await?;
    let row = db::find_project_invite_code(&mut tx, &code_hash(code))
        .await?
        .ok_or(IdentityError::InvalidInviteCode)?;
    if row.attempts >= MAX_PAIRING_ATTEMPTS {
        return Err(IdentityError::TooManyAttempts);
    }
    if row.redeemed_by_key_id.is_some() {
        return Err(IdentityError::InvalidInviteCode);
    }
    if row.expires_at <= Utc::now() {
        db::record_invite_failure(&mut tx, row.id).await?;
        tx.commit().await?;
        return Err(IdentityError::InviteCodeExpired);
    }
    // Push-serialization change (design §3, open point 2): authorization
    // writers take the project row lock first, so a join serializes with
    // pushes, deletions, and other membership changes. The project read
    // below then happens under the lock.
    if !db::lock_project_row(&mut tx, row.project_id).await? {
        return Err(IdentityError::InvalidInviteCode);
    }
    let project = db::find_project(&mut tx, row.project_id)
        .await?
        .ok_or(IdentityError::InvalidInviteCode)?;
    if project.deleted_at.is_some() {
        return Err(IdentityError::InvalidInviteCode);
    }
    // The key must be fresh: reusing a registered key would violate the
    // key-hash uniqueness constraint.
    if db::find_device_key_by_hash(&mut tx, &api_key_hash(&key_bytes))
        .await?
        .is_some()
    {
        return Err(IdentityError::InvalidApiKey);
    }
    // New identity: a user that is not the Hub owner, with their first key.
    let user_id = db::create_user(&mut tx).await?;
    let key_id = db::add_device_key_with_hash(
        &mut tx,
        user_id,
        &api_key_hash(&key_bytes),
        label,
        "bearer-v1",
    )
    .await?;
    db::set_user_display_name(&mut tx, user_id, display_name).await?;
    // Claim atomically; a racing join that loses the claim rolls back the
    // user and key created above.
    if !db::claim_project_invite_code(&mut tx, row.id, key_id).await? {
        return Err(IdentityError::InvalidInviteCode);
    }
    db::add_collaborator(&mut tx, row.project_id, key_id, user_id, &row.role).await?;
    db::record_audit(
        &mut tx,
        Some(key_id),
        "project.member_join",
        Some(row.project_id),
    )
    .await?;
    tx.commit().await?;
    Ok(JoinedProject {
        user_id,
        key_id,
        project_id: row.project_id,
    })
}

/// Redeem a project invite code: the actor's device key becomes a
/// collaborator of the project (M4 design §2). The code is claimed
/// atomically; failures on an existing code count toward the attempt
/// limit. Owners and existing members cannot redeem (they already have
/// access; the code is not consumed). Returns the project id.
pub async fn redeem_project_invite_code(
    conn: &mut PgConnection,
    code: &str,
    actor_key_id: Uuid,
) -> Result<Uuid, IdentityError> {
    let key = require_active_key(conn, actor_key_id).await?;
    let mut tx = conn.begin().await?;
    let row = db::find_project_invite_code(&mut tx, &code_hash(code))
        .await?
        .ok_or(IdentityError::InvalidInviteCode)?;
    if row.attempts >= MAX_PAIRING_ATTEMPTS {
        return Err(IdentityError::TooManyAttempts);
    }
    if row.redeemed_by_key_id.is_some() {
        return Err(IdentityError::InvalidInviteCode);
    }
    if row.expires_at <= Utc::now() {
        db::record_invite_failure(&mut tx, row.id).await?;
        tx.commit().await?;
        return Err(IdentityError::InviteCodeExpired);
    }
    // Push-serialization change (design §3, open point 2): same project row
    // lock as pushes; the project and membership reads below happen under
    // it, so a redeem serializes with in-flight pushes and removals.
    if !db::lock_project_row(&mut tx, row.project_id).await? {
        return Err(IdentityError::InvalidInviteCode);
    }
    let project = db::find_project(&mut tx, row.project_id)
        .await?
        .ok_or(IdentityError::InvalidInviteCode)?;
    if project.deleted_at.is_some() || project.owner_user_id == key.user_id {
        return Err(IdentityError::InvalidInviteCode);
    }
    if db::is_project_member(&mut tx, row.project_id, actor_key_id).await? {
        return Err(IdentityError::InvalidInviteCode);
    }
    if !db::claim_project_invite_code(&mut tx, row.id, actor_key_id).await? {
        return Err(IdentityError::InvalidInviteCode);
    }
    db::add_collaborator(
        &mut tx,
        row.project_id,
        actor_key_id,
        key.user_id,
        &row.role,
    )
    .await?;
    db::record_audit(
        &mut tx,
        Some(actor_key_id),
        "project_invite_redeemed",
        Some(row.project_id),
    )
    .await?;
    tx.commit().await?;
    Ok(row.project_id)
}
