//! Route definitions (M1 design §2; M2 design §3–§4). Public routes:
//! enroll, pair, recover, health. Authenticated routes (ed25519-v1
//! middleware): pairing-codes, keys, audit, and the M2 owner endpoints
//! (collections, photos, rendition upload, shares). Rate limiting wraps
//! both groups (design §8).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use lumenark_hub_db as db;
use lumenark_hub_identity as identity;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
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
    created_at: DateTime<Utc>,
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

// ---------------------------------------------------------------------------
// M2 owner endpoints (design §3–§4)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct CollectionRequest {
    name: String,
}

#[derive(Serialize)]
pub struct CollectionResponse {
    id: Uuid,
    name: String,
    created_at: DateTime<Utc>,
}

fn empty_object() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

#[derive(Deserialize)]
pub struct PhotoRequest {
    #[serde(default)]
    title: String,
    #[serde(default)]
    caption: String,
    capture_time: Option<DateTime<Utc>>,
    #[serde(default = "empty_object")]
    metadata: serde_json::Value,
}

#[derive(Serialize)]
pub struct PhotoResponse {
    id: Uuid,
    collection_id: Uuid,
    title: String,
    caption: String,
    capture_time: Option<DateTime<Utc>>,
    metadata: serde_json::Value,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub struct RenditionQuery {
    format: String,
    /// Client-declared pixel dimensions (the Hub does not transcode, ADR-010).
    width: u32,
    height: u32,
}

#[derive(Serialize)]
pub struct RenditionResponse {
    photo_id: Uuid,
    format: String,
    width: i32,
    height: i32,
    byte_size: i64,
    sha256: String,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub struct ShareRequest {
    collection_id: Uuid,
    tier: String,
    /// RFC 3339 UTC timestamp; must be in the future (OQ-5: expiration is
    /// mandatory until decided otherwise).
    expires_at: DateTime<Utc>,
    #[serde(default)]
    allow_location: bool,
    #[serde(default = "empty_object")]
    metadata_visibility: serde_json::Value,
}

#[derive(Serialize)]
pub struct ShareResponse {
    id: Uuid,
    collection_id: Uuid,
    tier: String,
    expires_at: DateTime<Utc>,
    revoked: bool,
    allow_location: bool,
    metadata_visibility: serde_json::Value,
    created_at: DateTime<Utc>,
    /// Visible contribution counts (M3 design §2).
    contribution_counts: db::ContributionCounts,
}

#[derive(Serialize)]
pub struct ShareCreatedResponse {
    id: Uuid,
    collection_id: Uuid,
    tier: String,
    expires_at: DateTime<Utc>,
    allow_location: bool,
    metadata_visibility: serde_json::Value,
    created_at: DateTime<Utc>,
    /// The share link; the token is shown only once (M2 design §4).
    url: String,
}

pub(crate) fn not_found(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        format!("{what} not found"),
    )
}

/// The authenticated key's row (the auth middleware already verified it).
async fn authed_key(conn: &mut PgConnection, key_id: Uuid) -> Result<db::DeviceKeyRow, ApiError> {
    identity::require_active_key(conn, key_id)
        .await
        .map_err(ApiError::from)
}

/// Load a collection only if it belongs to `user_id`; foreign and missing
/// collections are indistinguishable (404, no existence leak).
async fn owned_collection(
    conn: &mut PgConnection,
    user_id: Uuid,
    collection_id: Uuid,
) -> Result<db::CollectionRow, ApiError> {
    match db::find_collection(conn, collection_id).await? {
        Some(collection) if collection.owner_user_id == user_id => Ok(collection),
        _ => Err(not_found("collection")),
    }
}

/// Serialize a share for the owner API. Never includes the token hash.
fn share_response(row: &db::ShareRow, counts: &db::ContributionCounts) -> ShareResponse {
    ShareResponse {
        id: row.id,
        collection_id: row.collection_id,
        tier: row.tier.clone(),
        expires_at: row.expires_at,
        revoked: row.revoked_at.is_some(),
        allow_location: row.allow_location,
        metadata_visibility: row.metadata_visibility.clone(),
        created_at: row.created_at,
        contribution_counts: *counts,
    }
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
        .route("/collections", post(create_collection))
        .route("/collections/{id}/photos", post(create_photo))
        .route("/photos/{id}/rendition", put(upload_rendition))
        .route("/photos/{id}", delete(delete_photo))
        .route("/shares", post(create_share).get(list_shares))
        .route("/shares/{id}", delete(revoke_share).patch(patch_share))
        .route("/shares/{id}/contributions", get(list_share_contributions))
        .route("/contributions/{kind}/{id}", patch(moderate_contribution))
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

async fn create_collection(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Json(req): Json<CollectionRequest>,
) -> Result<(StatusCode, Json<CollectionResponse>), ApiError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(ApiError::bad_request("name must be 1-200 characters"));
    }
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let id = db::create_collection(&mut conn, key.user_id, name).await?;
    db::record_audit(&mut conn, Some(key_id), "collection.create", Some(id)).await?;
    let row = db::find_collection(&mut conn, id)
        .await?
        .ok_or_else(|| ApiError::internal("collection vanished after insert"))?;
    Ok((
        StatusCode::CREATED,
        Json(CollectionResponse {
            id: row.id,
            name: row.name,
            created_at: row.created_at,
        }),
    ))
}

async fn create_photo(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(collection_id): Path<Uuid>,
    Json(req): Json<PhotoRequest>,
) -> Result<(StatusCode, Json<PhotoResponse>), ApiError> {
    let title = req.title.trim();
    let caption = req.caption.trim();
    if title.chars().count() > 500 || caption.chars().count() > 5000 {
        return Err(ApiError::bad_request(
            "title up to 500 and caption up to 5000 characters",
        ));
    }
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    owned_collection(&mut conn, key.user_id, collection_id).await?;
    let id = db::create_photo(
        &mut conn,
        collection_id,
        title,
        caption,
        req.capture_time,
        &req.metadata,
    )
    .await?;
    db::record_audit(&mut conn, Some(key_id), "photo.create", Some(id)).await?;
    let row = db::find_photo(&mut conn, id)
        .await?
        .ok_or_else(|| ApiError::internal("photo vanished after insert"))?;
    Ok((
        StatusCode::CREATED,
        Json(PhotoResponse {
            id: row.id,
            collection_id: row.collection_id,
            title: row.title,
            caption: row.caption,
            capture_time: row.capture_time,
            metadata: row.metadata,
            created_at: row.created_at,
        }),
    ))
}

async fn upload_rendition(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(photo_id): Path<Uuid>,
    Query(query): Query<RenditionQuery>,
    body: axum::body::Bytes,
) -> Result<Json<RenditionResponse>, ApiError> {
    let format = match query.format.as_str() {
        "jpeg" | "webp" => query.format.as_str(),
        _ => return Err(ApiError::bad_request("format must be jpeg or webp")),
    };
    if query.width == 0 || query.width > 10_000 || query.height == 0 || query.height > 10_000 {
        return Err(ApiError::bad_request(
            "width/height must be 1-10000 (client-declared)",
        ));
    }
    if body.is_empty() {
        return Err(ApiError::bad_request("empty rendition body"));
    }
    if body.len() > state.max_rendition_bytes {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!(
                "rendition exceeds the {} byte limit",
                state.max_rendition_bytes
            ),
        ));
    }
    let sniffed = lumenark_hub_core::sniff_image_format(&body)
        .ok_or_else(|| ApiError::bad_request("unrecognized image bytes (expected JPEG or WebP)"))?;
    if sniffed != format {
        return Err(ApiError::bad_request(format!(
            "body looks like {sniffed}, not {format}"
        )));
    }

    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let photo = db::find_photo(&mut conn, photo_id)
        .await?
        .ok_or_else(|| not_found("photo"))?;
    owned_collection(&mut conn, key.user_id, photo.collection_id).await?;

    let sha256 = lumenark_hub_core::to_hex(&lumenark_hub_core::sha256_bytes(&body));
    let storage_key = lumenark_hub_storage::rendition_key(photo.collection_id, photo_id, format);
    state.store.put(&storage_key, &body).await.map_err(|err| {
        eprintln!("lumenark-hub: storage error: {err}");
        ApiError::internal("storage error")
    })?;
    db::upsert_rendition(
        &mut conn,
        photo_id,
        format,
        query.width as i32,
        query.height as i32,
        body.len() as i64,
        &sha256,
        &storage_key,
    )
    .await?;
    db::record_audit(&mut conn, Some(key_id), "rendition.upload", Some(photo_id)).await?;

    let row = db::find_rendition(&mut conn, photo_id, format)
        .await?
        .ok_or_else(|| ApiError::internal("rendition vanished after upsert"))?;
    Ok(Json(RenditionResponse {
        photo_id: row.photo_id,
        format: row.format,
        width: row.width,
        height: row.height,
        byte_size: row.byte_size,
        sha256: row.sha256,
        created_at: row.created_at,
    }))
}

async fn create_share(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Json(req): Json<ShareRequest>,
) -> Result<(StatusCode, Json<ShareCreatedResponse>), ApiError> {
    if !matches!(req.tier.as_str(), "read" | "comment" | "comment+rate") {
        return Err(ApiError::bad_request(
            "tier must be read, comment, or comment+rate",
        ));
    }
    if req.expires_at <= Utc::now() {
        return Err(ApiError::bad_request(
            "expires_at must be in the future (UTC)",
        ));
    }
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    owned_collection(&mut conn, key.user_id, req.collection_id).await?;

    // 256-bit random token, Crockford-encoded for transcription; only its
    // SHA-256 hash is stored (M2 design §4).
    let mut token_bytes = [0u8; 32];
    rand::fill(&mut token_bytes);
    let token = lumenark_hub_core::crockford::encode(&token_bytes);
    let token_hash = lumenark_hub_core::sha256_bytes(token.as_bytes());

    let id = db::create_share(
        &mut conn,
        req.collection_id,
        &token_hash,
        &req.tier,
        req.expires_at,
        req.allow_location,
        &req.metadata_visibility,
    )
    .await?;
    db::record_audit(&mut conn, Some(key_id), "share.create", Some(id)).await?;
    let row = db::find_share(&mut conn, id)
        .await?
        .ok_or_else(|| ApiError::internal("share vanished after insert"))?;
    Ok((
        StatusCode::CREATED,
        Json(ShareCreatedResponse {
            id: row.id,
            collection_id: row.collection_id,
            tier: row.tier,
            expires_at: row.expires_at,
            allow_location: row.allow_location,
            metadata_visibility: row.metadata_visibility,
            created_at: row.created_at,
            url: format!("/s/{token}"),
        }),
    ))
}

async fn list_shares(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Json<Vec<ShareResponse>>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let rows = db::list_shares_for_owner(&mut conn, key.user_id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let counts = db::count_share_contributions(&mut conn, row.id).await?;
        out.push(share_response(row, &counts));
    }
    Ok(Json(out))
}

async fn revoke_share(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(share_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let share = db::find_share(&mut conn, share_id)
        .await?
        .ok_or_else(|| not_found("share"))?;
    owned_collection(&mut conn, key.user_id, share.collection_id).await?;
    if db::revoke_share(&mut conn, share_id).await? {
        db::record_audit(&mut conn, Some(key_id), "share.revoke", Some(share_id)).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Share update payload (M3 design §2): either field optional, at least one
/// required; unset fields keep their current values.
#[derive(Deserialize)]
pub struct SharePatchRequest {
    tier: Option<String>,
    expires_at: Option<DateTime<Utc>>,
}

/// Change a share's tier and/or expiration; changes take effect on the next
/// request (M3 design §2, sharing spec "Share Management").
async fn patch_share(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(share_id): Path<Uuid>,
    Json(req): Json<SharePatchRequest>,
) -> Result<Json<ShareResponse>, ApiError> {
    if req.tier.is_none() && req.expires_at.is_none() {
        return Err(ApiError::bad_request(
            "at least one of tier or expires_at is required",
        ));
    }
    if let Some(tier) = &req.tier {
        if !matches!(tier.as_str(), "read" | "comment" | "comment+rate") {
            return Err(ApiError::bad_request(
                "tier must be read, comment, or comment+rate",
            ));
        }
    }
    if let Some(expires) = req.expires_at {
        if expires <= Utc::now() {
            return Err(ApiError::bad_request(
                "expires_at must be in the future (UTC)",
            ));
        }
    }
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let share = db::find_share(&mut conn, share_id)
        .await?
        .ok_or_else(|| not_found("share"))?;
    owned_collection(&mut conn, key.user_id, share.collection_id).await?;
    db::update_share(&mut conn, share_id, req.tier.as_deref(), req.expires_at).await?;
    db::record_audit(&mut conn, Some(key_id), "share.update", Some(share_id)).await?;
    let row = db::find_share(&mut conn, share_id)
        .await?
        .ok_or_else(|| ApiError::internal("share vanished after update"))?;
    let counts = db::count_share_contributions(&mut conn, share_id).await?;
    Ok(Json(share_response(&row, &counts)))
}

/// Soft-remove a photo (M3 design §5): sets `removed_at`; the gallery grid,
/// detail, rendition serving, and contribution endpoints then 404 it.
/// Idempotent; rendition rows and files remain (M4/M6 cleanup). Audit:
/// `photo.remove`.
async fn delete_photo(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(photo_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let photo = db::find_photo(&mut conn, photo_id)
        .await?
        .ok_or_else(|| not_found("photo"))?;
    owned_collection(&mut conn, key.user_id, photo.collection_id).await?;
    if db::remove_photo(&mut conn, photo_id).await? {
        db::record_audit(&mut conn, Some(key_id), "photo.remove", Some(photo_id)).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Owner moderation list of a share's contributions, including hidden and
/// tombstoned rows (M3 design §4).
#[derive(Serialize)]
pub struct ShareContributionsResponse {
    share_id: Uuid,
    comments: Vec<db::CommentRow>,
    ratings: Vec<db::RatingEntryRow>,
    color_tags: Vec<db::ColorTagEntryRow>,
}

/// List all contributions of one of the owner's shares, including hidden and
/// tombstoned rows (M3 design §4).
async fn list_share_contributions(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(share_id): Path<Uuid>,
) -> Result<Json<ShareContributionsResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let share = db::find_share(&mut conn, share_id)
        .await?
        .ok_or_else(|| not_found("share"))?;
    owned_collection(&mut conn, key.user_id, share.collection_id).await?;
    let comments = db::list_moderation_comments(&mut conn, share_id).await?;
    let ratings = db::list_moderation_ratings(&mut conn, share_id).await?;
    let color_tags = db::list_moderation_color_tags(&mut conn, share_id).await?;
    Ok(Json(ShareContributionsResponse {
        share_id,
        comments,
        ratings,
        color_tags,
    }))
}

/// Verify the share that owns a contribution belongs to the authenticated
/// user; foreign and missing shares are indistinguishable (404, no existence
/// leak).
async fn owned_contribution_share(
    conn: &mut PgConnection,
    user_id: Uuid,
    share_id: Uuid,
) -> Result<(), ApiError> {
    let share = db::find_share(conn, share_id)
        .await?
        .ok_or_else(|| not_found("contribution"))?;
    owned_collection(conn, user_id, share.collection_id)
        .await
        .map(|_| ())
}

/// Moderation payload (M3 design §4). Comments map to their tombstone
/// column; ratings and color tags to the hidden column.
#[derive(Deserialize)]
pub struct ModerationRequest {
    hidden: bool,
}

#[derive(Serialize)]
pub struct ModerationResponse {
    id: Uuid,
    kind: String,
    hidden: bool,
}

/// Hide or unhide one contribution of the owner's share (M3 design §4).
/// Ownership is checked via the contribution's share and collection before
/// any mutation. Audit: `<kind>.hide` / `<kind>.unhide` with the
/// contribution id as target.
async fn moderate_contribution(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path((kind, contribution_id)): Path<(String, Uuid)>,
    Json(req): Json<ModerationRequest>,
) -> Result<Json<ModerationResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let (share_id, singular): (Uuid, &str) = match kind.as_str() {
        "comments" => (
            db::find_comment(&mut conn, contribution_id)
                .await?
                .ok_or_else(|| not_found("contribution"))?
                .share_id,
            "comment",
        ),
        "ratings" => (
            db::find_rating(&mut conn, contribution_id)
                .await?
                .ok_or_else(|| not_found("contribution"))?
                .share_id,
            "rating",
        ),
        "color_tags" => (
            db::find_color_tag(&mut conn, contribution_id)
                .await?
                .ok_or_else(|| not_found("contribution"))?
                .share_id,
            "color_tag",
        ),
        _ => {
            return Err(ApiError::bad_request(
                "kind must be comments, ratings, or color_tags",
            ));
        }
    };
    owned_contribution_share(&mut conn, key.user_id, share_id).await?;
    match kind.as_str() {
        "comments" => {
            db::set_comment_tombstone(&mut conn, contribution_id, req.hidden).await?;
        }
        "ratings" => {
            db::set_rating_hidden(&mut conn, contribution_id, req.hidden).await?;
        }
        "color_tags" => {
            db::set_color_tag_hidden(&mut conn, contribution_id, req.hidden).await?;
        }
        _ => {
            return Err(ApiError::bad_request(
                "kind must be comments, ratings, or color_tags",
            ));
        }
    }
    let action = if req.hidden { "hide" } else { "unhide" };
    db::record_audit(
        &mut conn,
        Some(key_id),
        &format!("{singular}.{action}"),
        Some(contribution_id),
    )
    .await?;
    Ok(Json(ModerationResponse {
        id: contribution_id,
        kind,
        hidden: req.hidden,
    }))
}
