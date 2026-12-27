//! Route definitions (design §2). Public routes: enroll, pair, recover,
//! health. Authenticated routes (ed25519-v1 middleware): pairing-codes,
//! keys, audit. Rate limiting wraps both groups (design §8).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use lumenark_hub_db as db;
use lumenark_hub_identity as identity;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::auth;
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct KeyRequest {
    /// Hex-encoded 32-byte ed25519 public key.
    public_key: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
pub struct PairRequest {
    code: String,
    public_key: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
pub struct RecoverRequest {
    code: String,
    public_key: String,
    #[serde(default)]
    label: String,
}

#[derive(Serialize)]
pub struct EnrollResponse {
    user_id: Uuid,
    key_id: Uuid,
    recovery_code: String,
    warning: &'static str,
}

#[derive(Serialize)]
pub struct CodeResponse {
    code: String,
    expires_in_seconds: i64,
}

#[derive(Serialize)]
pub struct KeyResponse {
    id: Uuid,
    label: String,
    algorithm: String,
    created_at: chrono::DateTime<chrono::Utc>,
    revoked: bool,
}

#[derive(Serialize)]
pub struct KeyIdResponse {
    key_id: Uuid,
}

const RECOVERY_WARNING: &str = "Store this recovery code offline now; it is shown only \
     once. Losing all device keys without it locks you out (identity spec).";

fn decode_public_key(hex: &str) -> Result<Vec<u8>, ApiError> {
    lumenark_hub_core::from_hex(hex)
        .filter(|bytes| bytes.len() == 32)
        .ok_or_else(|| ApiError::bad_request("public_key must be 32 bytes, hex-encoded"))
}

pub fn router(state: AppState) -> Router {
    let public = Router::new()
        .route("/enroll", post(enroll))
        .route("/pair", post(pair))
        .route("/recover", post(recover))
        .route("/health", get(health))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::rate_limit,
        ));

    let authed = Router::new()
        .route("/pairing-codes", post(create_pairing_code))
        .route("/keys", get(list_keys))
        .route("/keys/{id}", delete(revoke_key))
        .route("/audit", get(list_audit))
        // Last added layer runs first: rate limiting before authentication.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::auth_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::rate_limit,
        ));

    Router::new()
        .nest("/api/v1", public.merge(authed))
        .with_state(state)
}

async fn health() -> &'static str {
    "ok"
}

async fn enroll(
    State(state): State<AppState>,
    Json(req): Json<KeyRequest>,
) -> Result<Json<EnrollResponse>, ApiError> {
    let public_key = decode_public_key(&req.public_key)?;
    let mut conn = state.pool.acquire().await?;
    let enrollment = identity::enroll(&mut conn, &public_key, &req.label).await?;
    Ok(Json(EnrollResponse {
        user_id: enrollment.user_id,
        key_id: enrollment.key_id,
        recovery_code: enrollment.recovery_code,
        warning: RECOVERY_WARNING,
    }))
}

async fn pair(
    State(state): State<AppState>,
    Json(req): Json<PairRequest>,
) -> Result<Json<KeyIdResponse>, ApiError> {
    let public_key = decode_public_key(&req.public_key)?;
    let mut conn = state.pool.acquire().await?;
    let key_id =
        identity::redeem_pairing_code(&mut conn, &req.code, &public_key, &req.label).await?;
    Ok(Json(KeyIdResponse { key_id }))
}

async fn recover(
    State(state): State<AppState>,
    Json(req): Json<RecoverRequest>,
) -> Result<Json<KeyIdResponse>, ApiError> {
    let public_key = decode_public_key(&req.public_key)?;
    let mut conn = state.pool.acquire().await?;
    let key_id = identity::recover(&mut conn, &req.code, &public_key, &req.label).await?;
    Ok(Json(KeyIdResponse { key_id }))
}

async fn create_pairing_code(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Json<CodeResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let code = identity::create_pairing_code(&mut conn, key_id).await?;
    Ok(Json(CodeResponse {
        code,
        expires_in_seconds: 600,
    }))
}

async fn list_keys(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Json<Vec<KeyResponse>>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let keys = identity::list_keys(&mut conn, key_id).await?;
    Ok(Json(
        keys.into_iter()
            .map(|k| KeyResponse {
                id: k.id,
                label: k.label,
                algorithm: k.algorithm,
                created_at: k.created_at,
                revoked: k.revoked_at.is_some(),
            })
            .collect(),
    ))
}

async fn revoke_key(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(target): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    identity::revoke_key(&mut conn, key_id, target).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_audit(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Json<Vec<db::AuditRow>>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    identity::require_active_key(&mut conn, key_id).await?;
    let rows = db::list_audit(&mut conn, 100).await?;
    Ok(Json(rows))
}
