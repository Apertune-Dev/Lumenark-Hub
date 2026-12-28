//! Route definitions (M1 design §2; M2 design §3–§4). Public routes:
//! enroll, pair, recover, health. Authenticated routes (ed25519-v1
//! middleware): pairing-codes, keys, audit, and the M2 owner endpoints
//! (collections, photos, rendition upload, shares). Rate limiting wraps
//! both groups (design §8).

use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use lumenark_hub_db as db;
use lumenark_hub_identity as identity;
use serde::{Deserialize, Serialize};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

use crate::AppState;
use crate::auth;
use crate::error::ApiError;
use crate::events;

#[derive(Deserialize)]
pub struct KeyRequest {
    /// Client-generated API key: 64 hex characters (32 bytes, M3.5/ADR-012).
    api_key: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
pub struct PairRequest {
    code: String,
    api_key: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
pub struct RecoverRequest {
    code: String,
    api_key: String,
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

/// Version report returned by `GET /api/v1/version` (M6 slice 2).
#[derive(Serialize)]
pub struct VersionResponse {
    api_version: &'static str,
    hub_version: &'static str,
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

/// Response of `POST /api/v1/recover` (H7): the new key id plus a NEW
/// recovery code, created in the same transaction and shown exactly once.
#[derive(Serialize)]
pub struct RecoverResponse {
    key_id: Uuid,
    recovery_code: String,
    warning: &'static str,
}

/// Response of `POST /api/v1/recovery-code` (H7, Hub owner only): the
/// replacement recovery code, shown exactly once.
#[derive(Serialize)]
pub struct RecoveryCodeResponse {
    recovery_code: String,
    warning: &'static str,
}

const RECOVERY_WARNING: &str = "Store this recovery code offline now; it is shown only \
     once. Losing all device keys without it locks you out (identity spec).";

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

/// Hub-owner guard (desktop-client-support slice 2, H1): the key's user
/// must be the Hub owner. Everyone else gets 403 `forbidden` — including
/// for `GET /audit`, which must not expose the whole Hub's log to any key.
async fn require_hub_owner(
    conn: &mut PgConnection,
    key_id: Uuid,
) -> Result<db::DeviceKeyRow, ApiError> {
    let key = authed_key(conn, key_id).await?;
    if !db::is_hub_owner(conn, key.user_id).await? {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "hub owner only",
        ));
    }
    Ok(key)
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
    // Body limit for relay uploads, captured before state moves into the
    // router (M4 slice 4).
    let relay_limit = state.max_file_relay_bytes;
    // Body limit for change pushes, captured before state moves into the
    // router (desktop-client-support slice 1, design §H4): edit graphs
    // with painted masks can exceed axum's 2 MiB default.
    let push_limit = state.max_push_bytes;
    // Body limit for rendition uploads, captured before state moves into
    // the router (M6 slice 1): axum's default 2 MiB would otherwise
    // reject uploads the configured cap allows.
    let rendition_limit = state.max_rendition_bytes;
    let public = Router::new()
        .route("/enroll", post(enroll))
        .route("/pair", post(pair))
        .route("/recover", post(recover))
        // Desktop-client-support slice 2 (H1): invitees without a Hub
        // identity join with their own fresh key; rate-limited per IP like
        // /pair (public group limiter).
        .route("/projects/invitations/join", post(join_project_invitation))
        .route("/health", get(health))
        // M6 slice 2 (OQ-17, design §3): public version report so
        // clients can check API compatibility before authenticating.
        .route("/version", get(version))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::rate_limit,
        ));

    let authed = Router::new()
        .route("/pairing-codes", post(create_pairing_code))
        // Desktop-client-support slice 5 (H7): Hub owner only; replaces the
        // active recovery code, returned exactly once.
        .route("/recovery-code", post(rotate_recovery_code))
        .route("/keys", get(list_keys))
        .route("/keys/{id}", delete(revoke_key))
        .route("/audit", get(list_audit))
        .route("/collections", post(create_collection))
        .route("/collections/{id}/photos", post(create_photo))
        // M6 slice 1 (design §1a): the rendition route carries its own
        // body limit (web-sized images can exceed axum's 2 MiB default);
        // the handler's own size check remains the authoritative cap.
        .route(
            "/photos/{id}/rendition",
            put(upload_rendition).layer(axum::extract::DefaultBodyLimit::max(rendition_limit)),
        )
        .route("/photos/{id}", delete(delete_photo))
        .route("/shares", post(create_share).get(list_shares))
        .route("/shares/{id}", delete(revoke_share).patch(patch_share))
        .route("/shares/{id}/contributions", get(list_share_contributions))
        .route("/contributions/{kind}/{id}", patch(moderate_contribution))
        // M4 collaboration & sync (design §2): projects, invitations,
        // collaborators, display names. Change sync and file requests
        // arrive with their own slices.
        .route("/projects", post(create_project).get(list_projects))
        .route(
            "/projects/{id}",
            get(get_project).patch(patch_project).delete(delete_project),
        )
        .route(
            "/projects/{id}/collaborators",
            get(list_project_collaborators),
        )
        .route(
            "/projects/{id}/collaborators/{key_id}",
            delete(remove_project_collaborator).patch(update_collaborator_role),
        )
        // Desktop-client-support slice 2 (H1): members leave a project
        // themselves; the owner gets 400.
        .route("/projects/{id}/membership", delete(leave_project))
        .route(
            "/projects/{id}/invite-codes",
            post(create_project_invite_code),
        )
        .route(
            "/projects/invitations/redeem",
            post(redeem_project_invitation),
        )
        .route("/identity/display-name", patch(set_display_name))
        // M4 slice 3 (design §3): change log & sync. The push carries its
        // own body limit (desktop-client-support slice 1, design §H4): the
        // middleware answers over-limit pushes with the JSON 413
        // `too_large` error; DefaultBodyLimit at the same value is the
        // backstop for the buffered body.
        .route(
            "/projects/{id}/changes",
            post(push_changes)
                .layer::<_, std::convert::Infallible>(axum::middleware::from_fn_with_state(
                    state.clone(),
                    push_body_limit,
                ))
                .layer(axum::extract::DefaultBodyLimit::max(push_limit))
                .get(pull_changes),
        )
        .route("/projects/{id}/snapshot", get(get_project_snapshot))
        // M4 slice 4 (design §4): store-and-forward file requests. The
        // relay upload route carries its own body limit (originals are
        // large); axum's default 2 MiB would otherwise apply.
        .route("/projects/{id}/file-requests", post(create_file_request))
        .route(
            "/file-requests/{id}",
            get(get_file_request).delete(cancel_file_request),
        )
        .route(
            "/file-requests/{id}/file",
            put(upload_file_request_file)
                .get(download_file_request_file)
                .layer(axum::extract::DefaultBodyLimit::max(relay_limit)),
        )
        // M5 slice 2 (design §3–§4): outcome reports + project audit view.
        .route("/projects/{id}/resolutions", post(report_resolution))
        .route("/projects/{id}/audit", get(get_project_audit))
        // Last added layer runs first: combined authentication and rate
        // limiting (desktop-client-support slice 1, design §H2) — valid
        // keys are limited per key, requests without a valid key per IP.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::auth_and_rate_limit,
        ));

    // Change notifications (design §2): a long-lived SSE stream, so it is
    // exempt from the per-minute request limiter and bounded by the per-key
    // stream cap instead. Authentication is the same bearer middleware.
    let events = Router::new()
        .route("/events", get(events::events_handler))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::auth_middleware,
        ));

    Router::new()
        .nest("/api/v1", public.merge(authed).merge(events))
        .with_state(state)
}

async fn health() -> &'static str {
    "ok"
}

/// Body size limit for change pushes (desktop-client-support slice 1,
/// design §H4). Buffers the body up to `max_push_bytes` and answers
/// over-limit pushes with the JSON `413 too_large` error stating the
/// limit, instead of axum's plain-text rejection. Runs after
/// authentication (group layer), so unauthenticated pushes are refused
/// before any buffering. The route's `DefaultBodyLimit` is set to the same
/// value as a backstop for the buffered body.
async fn push_body_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let limit = state.max_push_bytes;
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, limit).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!("push exceeds the {limit} byte limit"),
            )
            .into_response();
        }
    };
    let request = Request::from_parts(parts, axum::body::Body::from(bytes));
    next.run(request).await
}

/// API version report (M6 slice 2, OQ-17, design §3). `api_version` is
/// the stable `/api/v1` major; `hub_version` is the crate version.
/// Public like /health: it exposes no sensitive data and lets clients
/// report version mismatches clearly (platform spec COMP-01).
async fn version() -> Json<VersionResponse> {
    Json(VersionResponse {
        api_version: "1",
        hub_version: env!("CARGO_PKG_VERSION"),
    })
}

async fn enroll(
    State(state): State<AppState>,
    Json(req): Json<KeyRequest>,
) -> Result<Json<EnrollResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let enrollment = identity::enroll(&mut conn, &req.api_key, &req.label).await?;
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
    let mut conn = state.pool.acquire().await?;
    let key_id =
        identity::redeem_pairing_code(&mut conn, &req.code, &req.api_key, &req.label).await?;
    Ok(Json(KeyIdResponse { key_id }))
}

async fn recover(
    State(state): State<AppState>,
    Json(req): Json<RecoverRequest>,
) -> Result<Json<RecoverResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    // H7: the redeemed code is used up; a NEW recovery code is created in the
    // same transaction and returned exactly once, so a second loss of all keys
    // does not lock the owner out permanently.
    let recovery = identity::recover(&mut conn, &req.code, &req.api_key, &req.label).await?;
    Ok(Json(RecoverResponse {
        key_id: recovery.key_id,
        recovery_code: recovery.recovery_code,
        warning: RECOVERY_WARNING,
    }))
}

/// Hub owner only (H7): replace the active recovery code. The new code is
/// returned exactly once; the old one stops working immediately.
async fn rotate_recovery_code(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Json<RecoveryCodeResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    require_hub_owner(&mut conn, key_id).await?;
    let code = identity::rotate_recovery_code(&mut conn, key_id).await?;
    Ok(Json(RecoveryCodeResponse {
        recovery_code: code,
        warning: RECOVERY_WARNING,
    }))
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
    // Hub owner only (desktop-client-support slice 2, H1): the audit log
    // covers the whole Hub and must not be readable by any active key.
    require_hub_owner(&mut conn, key_id).await?;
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
    let key = require_hub_owner(&mut conn, key_id).await?;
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
    // H6: uploading one format removes the other format of that photo, so
    // an old WebP cannot hide a newly uploaded JPEG (and vice versa). The
    // row change is transactional with the upsert; the replaced file is
    // deleted best effort after commit.
    let other_format = if format == "jpeg" { "webp" } else { "jpeg" };
    let mut tx = conn.begin().await?;
    db::upsert_rendition(
        &mut tx,
        photo_id,
        format,
        query.width as i32,
        query.height as i32,
        body.len() as i64,
        &sha256,
        &storage_key,
    )
    .await?;
    let replaced = db::find_rendition(&mut tx, photo_id, other_format).await?;
    if replaced.is_some() {
        db::delete_rendition(&mut tx, photo_id, other_format).await?;
    }
    db::record_audit(&mut tx, Some(key_id), "rendition.upload", Some(photo_id)).await?;
    tx.commit().await?;
    if let Some(old) = replaced {
        if old.storage_key != storage_key {
            let _ = state.store.delete(&old.storage_key).await;
        }
    }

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
    let key = require_hub_owner(&mut conn, key_id).await?;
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
    // Photo-removal-file-deletion change: the soft-delete and the rendition
    // row deletion are one transaction, so a gallery can never serve a
    // removed photo's rendition row. The stored files are deleted best
    // effort after commit — failures are logged, not fatal (the photo is
    // already removed and no longer served; an orphaned file is an ops
    // cleanup issue, mirroring the relay-copy purge pattern).
    let mut tx = conn.begin().await?;
    let removed = db::remove_photo(&mut tx, photo_id).await?;
    let storage_keys = db::list_rendition_storage_keys(&mut tx, photo_id).await?;
    db::delete_renditions_for_photo(&mut tx, photo_id).await?;
    if removed {
        db::record_audit(&mut tx, Some(key_id), "photo.remove", Some(photo_id)).await?;
    }
    tx.commit().await?;
    for storage_key in storage_keys {
        if let Err(err) = state.store.delete(&storage_key).await {
            eprintln!("lumenark-hub: storage error deleting {storage_key}: {err}");
        }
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

// ---------------------------------------------------------------------------
// M4 collaboration & sync, slice 2 (design §2): projects, invitations,
// collaborators, display names.
// ---------------------------------------------------------------------------

/// Legacy column default for the deprecated file_cache_ttl_seconds column
/// (H8): the API ignores the field; new projects keep the column default.
const LEGACY_FILE_CACHE_TTL_DEFAULT: i32 = 86400;

#[derive(Deserialize)]
pub struct ProjectCreateRequest {
    name: String,
    /// OQ-1: original-file sync is opt-in per project, default off.
    #[serde(default)]
    original_sync_enabled: bool,
    /// Deprecated (desktop-client-support slice 4, H8): still accepted in
    /// requests but ignored — received files are never deleted
    /// automatically; responses always return null for this field.
    #[serde(default)]
    file_cache_ttl_seconds: Option<i32>,
    /// H8: opt-in propagation of photo file deletion to other members'
    /// computers; default false, owner-only to change.
    #[serde(default)]
    propagate_file_deletion: Option<bool>,
}

#[derive(Serialize)]
pub struct ProjectResponse {
    id: Uuid,
    owner_user_id: Uuid,
    name: String,
    original_sync_enabled: bool,
    /// Deprecated (H8): always null — the field is accepted in requests
    /// but ignored.
    file_cache_ttl_seconds: Option<i32>,
    /// H8: whether accepted photo tombstones stamp delete_files.
    propagate_file_deletion: bool,
    created_at: DateTime<Utc>,
    /// The caller's effective role (desktop-client-support slice 3, H3):
    /// "owner" for the owning user, otherwise their membership role
    /// ("view", "comment+rate", or "edit").
    role: String,
}

#[derive(Serialize)]
pub struct CollaboratorResponse {
    key_id: Uuid,
    user_id: Uuid,
    key_label: String,
    display_name: String,
    /// The member's role (desktop-client-support slice 3, H3).
    role: String,
    added_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct ProjectDetailResponse {
    #[serde(flatten)]
    project: ProjectResponse,
    collaborators: Vec<CollaboratorResponse>,
}

#[derive(Deserialize)]
pub struct ProjectPatchRequest {
    name: Option<String>,
    original_sync_enabled: Option<bool>,
    /// Deprecated (H8): accepted but ignored; always returned as null.
    file_cache_ttl_seconds: Option<i32>,
    /// H8: opt-in propagation of photo file deletion; owner-only.
    propagate_file_deletion: Option<bool>,
}

#[derive(Deserialize)]
pub struct InviteRedeemRequest {
    code: String,
}

/// Optional invite-code creation body (desktop-client-support slice 3, H3).
#[derive(Deserialize)]
pub struct InviteCodeCreateRequest {
    role: Option<String>,
}

/// Role-change request for PATCH collaborators/{key_id} (slice 3, H3).
#[derive(Deserialize)]
pub struct CollaboratorRoleRequest {
    role: String,
}

#[derive(Serialize)]
pub struct InviteRedeemedResponse {
    project_id: Uuid,
}

/// Join request for invitees without a Hub identity (desktop-client-support
/// slice 2, H1): the invite code plus a fresh client-generated API key.
#[derive(Deserialize)]
pub struct InviteJoinRequest {
    code: String,
    /// Client-generated API key: 64 hex characters (32 bytes, ADR-012).
    api_key: String,
    #[serde(default)]
    label: String,
    display_name: String,
}

#[derive(Serialize)]
pub struct InviteJoinedResponse {
    key_id: Uuid,
    project_id: Uuid,
}

#[derive(Deserialize)]
pub struct DisplayNameRequest {
    display_name: String,
}

#[derive(Serialize)]
pub struct DisplayNameResponse {
    display_name: String,
}

fn project_response(row: &db::ProjectRow, role: &str) -> ProjectResponse {
    ProjectResponse {
        id: row.id,
        owner_user_id: row.owner_user_id,
        name: row.name.clone(),
        original_sync_enabled: row.original_sync_enabled,
        // H8: deprecated field — always returned as null.
        file_cache_ttl_seconds: None,
        propagate_file_deletion: row.propagate_file_deletion,
        created_at: row.created_at,
        role: role.to_string(),
    }
}

/// The caller's effective role string for project responses
/// (desktop-client-support slice 3, H3): "owner" for the owning user,
/// otherwise their active membership role.
async fn caller_role_string(
    conn: &mut PgConnection,
    project: &db::ProjectRow,
    user_id: Uuid,
) -> Result<String, ApiError> {
    if project.owner_user_id == user_id {
        return Ok("owner".to_string());
    }
    db::member_role(conn, project.id, user_id)
        .await?
        .ok_or_else(|| ApiError::internal("membership role missing"))
}

fn collaborator_response(row: &db::CollaboratorRow) -> CollaboratorResponse {
    CollaboratorResponse {
        key_id: row.key_id,
        user_id: row.user_id,
        key_label: row.key_label.clone(),
        display_name: row.display_name.clone(),
        role: row.role.clone(),
        added_at: row.added_at,
    }
}

fn validate_project_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(ApiError::bad_request("name must be 1-200 characters"));
    }
    Ok(name)
}

/// H8: former members (removed, left, or members of a deleted project) get
/// 403 `membership_ended` — the only answer that tells a client its access
/// has ended. Strangers keep 404 so a project's existence does not leak.
fn membership_ended() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "membership_ended",
        "project membership has ended",
    )
}

/// Load a project only if the authenticated key is a member; non-members,
/// removed collaborators, and missing projects are indistinguishable (404,
/// no existence leak — the shares convention, M4 design §2). Former members
/// get 403 `membership_ended` instead (desktop-client-support slice 4, H8).
async fn member_project(
    conn: &mut PgConnection,
    key_id: Uuid,
    project_id: Uuid,
) -> Result<db::ProjectRow, ApiError> {
    let Some(project) = db::find_project(conn, project_id).await? else {
        return Err(not_found("project"));
    };
    match db::membership_state(conn, project_id, key_id).await? {
        db::MembershipState::Owner | db::MembershipState::Member
            if project.deleted_at.is_none() =>
        {
            Ok(project)
        }
        // H8: a former member (removed, left) or a member of a deleted
        // project learns its access has ended; only this answer may
        // authorize the client to delete received files.
        db::MembershipState::Ended | db::MembershipState::Member => Err(membership_ended()),
        // Owner of a deleted project and strangers keep 404 (unchanged;
        // no existence leak).
        _ => Err(not_found("project")),
    }
}

/// Load a project only if the authenticated key belongs to the owning
/// user; everything else is a 404 (owner-only endpoints).
async fn owned_project(
    conn: &mut PgConnection,
    key_id: Uuid,
    project_id: Uuid,
) -> Result<db::ProjectRow, ApiError> {
    let Some(project) = db::find_project(conn, project_id).await? else {
        return Err(not_found("project"));
    };
    match db::membership_state(conn, project_id, key_id).await? {
        db::MembershipState::Owner if project.deleted_at.is_none() => Ok(project),
        // H8: former members learn their access has ended even on
        // owner-only routes; strangers keep 404.
        db::MembershipState::Ended => Err(membership_ended()),
        _ => Err(not_found("project")),
    }
}

/// Create a collaborative project (M4 design §2); the owner's user is
/// implicitly a member via ownership. Audit: `project.create`.
async fn create_project(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Json(req): Json<ProjectCreateRequest>,
) -> Result<(StatusCode, Json<ProjectResponse>), ApiError> {
    let name = validate_project_name(&req.name)?;
    // H8: file_cache_ttl_seconds is deprecated — accepted but ignored.
    let _deprecated_ttl = req.file_cache_ttl_seconds;
    let mut conn = state.pool.acquire().await?;
    // Hub owner only (desktop-client-support slice 2, H1).
    let key = require_hub_owner(&mut conn, key_id).await?;
    let id = db::create_project(
        &mut conn,
        key.user_id,
        name,
        req.original_sync_enabled,
        LEGACY_FILE_CACHE_TTL_DEFAULT,
        req.propagate_file_deletion.unwrap_or(false),
    )
    .await?;
    db::record_audit(&mut conn, Some(key_id), "project.create", Some(id)).await?;
    let row = db::find_project(&mut conn, id)
        .await?
        .ok_or_else(|| ApiError::internal("project vanished after insert"))?;
    Ok((StatusCode::CREATED, Json(project_response(&row, "owner"))))
}

/// List the authenticated user's projects: owned plus collaborated on
/// (via any of the user's device keys); deleted projects are excluded.
/// Each entry carries the caller's effective role (H3).
async fn list_projects(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Json<Vec<ProjectResponse>>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let rows = db::list_projects_for_user(&mut conn, key.user_id).await?;
    let mut projects = Vec::with_capacity(rows.len());
    for row in &rows {
        let role = caller_role_string(&mut conn, row, key.user_id).await?;
        projects.push(project_response(row, &role));
    }
    Ok(Json(projects))
}

/// Project details for members: settings plus the collaborator list.
async fn get_project(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
) -> Result<Json<ProjectDetailResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let project = member_project(&mut conn, key_id, project_id).await?;
    let role = caller_role_string(&mut conn, &project, key.user_id).await?;
    let collaborators = db::list_collaborators(&mut conn, project_id).await?;
    Ok(Json(ProjectDetailResponse {
        project: project_response(&project, &role),
        collaborators: collaborators.iter().map(collaborator_response).collect(),
    }))
}

/// Update a project's name and/or settings; owner-only. Audit:
/// `project.update`.
async fn patch_project(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<ProjectPatchRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    // Authorization before validation: non-members must not learn anything
    // from validation errors (404, no existence leak).
    owned_project(&mut conn, key_id, project_id).await?;
    if req.name.is_none()
        && req.original_sync_enabled.is_none()
        && req.file_cache_ttl_seconds.is_none()
        && req.propagate_file_deletion.is_none()
    {
        return Err(ApiError::bad_request(
            "at least one of name, original_sync_enabled, file_cache_ttl_seconds, or \
             propagate_file_deletion is required",
        ));
    }
    let name = match &req.name {
        Some(name) => Some(validate_project_name(name)?),
        None => None,
    };
    // H8: file_cache_ttl_seconds is deprecated — accepted but ignored
    // (a PATCH carrying only it is an accepted no-op).
    let _deprecated_ttl = req.file_cache_ttl_seconds;
    db::update_project(
        &mut conn,
        project_id,
        name,
        req.original_sync_enabled,
        None,
        req.propagate_file_deletion,
    )
    .await?;
    // H8: propagate_file_deletion changes are audit-logged with details.
    if let Some(propagate) = req.propagate_file_deletion {
        let details = serde_json::json!({
            "project_id": project_id,
            "propagate_file_deletion": propagate,
        });
        db::record_audit_with_details(
            &mut conn,
            Some(key_id),
            "project.update",
            Some(project_id),
            &details,
        )
        .await?;
    } else {
        db::record_audit(&mut conn, Some(key_id), "project.update", Some(project_id)).await?;
    }
    let row = db::find_project(&mut conn, project_id)
        .await?
        .ok_or_else(|| ApiError::internal("project vanished after update"))?;
    Ok(Json(project_response(&row, "owner")))
}

/// Delete a project (owner-only): soft-delete, write a project-level
/// tombstone change record so collaborators learn of the deletion on their
/// next sync, and revoke all memberships — in one transaction (M4 design
/// §2, §5). No client files are touched. Audit: `project.delete`.
async fn delete_project(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    owned_project(&mut conn, key_id, project_id).await?;
    let display_name = db::find_user_display_name(&mut conn, key.user_id)
        .await?
        .unwrap_or_default();
    let mut tx = conn.begin().await?;
    // Push-serialization change (design §3): same project row lock as
    // push_changes, so a deletion serializes with in-flight pushes and the
    // tombstone is ordered consistently with them.
    if !db::lock_project_row(&mut tx, project_id).await? {
        return Err(not_found("project"));
    }
    db::soft_delete_project(&mut tx, project_id).await?;
    // Hub-originated record: the Hub clock supplies client_timestamp.
    let tombstone = db::NewProjectChange {
        id: Uuid::new_v4(),
        project_id,
        record_id: project_id,
        record_type: "project".to_string(),
        field: None,
        revision: 1,
        author_key_id: key_id,
        author_display_name: display_name,
        client_timestamp: Utc::now(),
        schema_version: 1,
        payload: empty_object(),
        tombstone: true,
        resolution: None,
        delete_files: false,
    };
    db::insert_project_change(&mut tx, &tombstone).await?;
    db::remove_all_collaborators(&mut tx, project_id).await?;
    db::record_audit(&mut tx, Some(key_id), "project.delete", Some(project_id)).await?;
    tx.commit().await?;
    // The tombstone grew the log; publish a hint (no members remain on a
    // deleted project, so streams filter it out — uniform with push).
    let cursor = db::max_project_change_seq(&mut conn, project_id).await?;
    events::publish_hint(&state, project_id, cursor);
    Ok(StatusCode::NO_CONTENT)
}

/// Create a single-use, 15-minute invite code for a project; owner-only
/// (M4 design §2). The code is shown once; only its SHA-256 hash is stored.
/// Optional JSON body `{"role": "view" | "comment+rate" | "edit"}` sets the
/// role the code grants (desktop-client-support slice 3, H3); no body (or no
/// JSON content type) grants "edit" (the pre-role behavior). The body is
/// read through axum's `Json` extractor like every other endpoint.
async fn create_project_invite_code(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
    req: Option<Json<InviteCodeCreateRequest>>,
) -> Result<Json<CodeResponse>, ApiError> {
    let requested = req.and_then(|Json(r)| r.role);
    let role = match requested.as_deref() {
        None => "edit",
        Some(r) => {
            if MemberRole::parse(r).is_none() {
                return Err(ApiError::bad_request(
                    "role must be view, comment+rate, or edit",
                ));
            }
            r
        }
    };
    let mut conn = state.pool.acquire().await?;
    owned_project(&mut conn, key_id, project_id).await?;
    let code = identity::create_project_invite_code(&mut conn, key_id, project_id, role).await?;
    Ok(Json(CodeResponse {
        code,
        expires_in_seconds: 15 * 60,
    }))
}

/// Redeem a project invite code: the authenticated key becomes a
/// collaborator (M4 design §2). Invalid, expired, used, or attempt-limited
/// codes are rejected with 403 `invalid_code`.
async fn redeem_project_invitation(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Json(req): Json<InviteRedeemRequest>,
) -> Result<Json<InviteRedeemedResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let project_id = identity::redeem_project_invite_code(&mut conn, &req.code, key_id).await?;
    // H5: hint to the affected user (all of their open streams).
    let key = authed_key(&mut conn, key_id).await?;
    events::publish(
        &state,
        events::EventHint::Membership {
            project_id,
            user_id: key.user_id,
        },
    );
    Ok(Json(InviteRedeemedResponse { project_id }))
}

/// Join a project with an invite code as a new identity (desktop-client-
/// support slice 2, H1). Public route (no key required): the invitee
/// brings a fresh client-generated API key; the Hub creates the user, the
/// key, and the membership in one transaction. Invalid, expired, used, or
/// attempt-limited codes are rejected with 403 `invalid_code`; a key that
/// is already registered is rejected with 400. Audit: `project.member_join`.
async fn join_project_invitation(
    State(state): State<AppState>,
    Json(req): Json<InviteJoinRequest>,
) -> Result<Json<InviteJoinedResponse>, ApiError> {
    let display_name = req.display_name.trim();
    if display_name.is_empty() || display_name.chars().count() > 100 {
        return Err(ApiError::bad_request(
            "display_name must be 1-100 characters",
        ));
    }
    let mut conn = state.pool.acquire().await?;
    let joined = identity::join_project_with_invite_code(
        &mut conn,
        &req.code,
        &req.api_key,
        &req.label,
        display_name,
    )
    .await?;
    // H5: hint to the new member's user.
    events::publish(
        &state,
        events::EventHint::Membership {
            project_id: joined.project_id,
            user_id: joined.user_id,
        },
    );
    Ok(Json(InviteJoinedResponse {
        key_id: joined.key_id,
        project_id: joined.project_id,
    }))
}

/// List a project's collaborators; members only.
async fn list_project_collaborators(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Vec<CollaboratorResponse>>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    member_project(&mut conn, key_id, project_id).await?;
    let rows = db::list_collaborators(&mut conn, project_id).await?;
    Ok(Json(rows.iter().map(collaborator_response).collect()))
}

/// Remove a collaborator, effective immediately; owner-only (M4 design §2).
/// Membership is per user (desktop-client-support slice 2, H1): every
/// active row of the target key's user is ended — records are kept, not
/// deleted. The owner's own keys cannot be removed. Already-synced changes
/// remain attributed to the removed key. Audit: `project_collaborator_removed`.
async fn remove_project_collaborator(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path((project_id, target_key_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let project = owned_project(&mut conn, key_id, project_id).await?;
    let target = db::find_device_key(&mut conn, target_key_id)
        .await?
        .ok_or_else(|| not_found("collaborator"))?;
    if target.user_id == project.owner_user_id {
        return Err(ApiError::bad_request("the owner's keys cannot be removed"));
    }
    // Push-serialization change (design §3, open point 2): authorization
    // writers take the same project row lock as pushes, so a removal
    // serializes with in-flight pushes.
    let mut tx = conn.begin().await?;
    db::lock_project_row(&mut tx, project_id).await?;
    if !db::remove_collaborator(&mut tx, project_id, target_key_id).await? {
        return Err(not_found("collaborator"));
    }
    db::record_audit(
        &mut tx,
        Some(key_id),
        "project_collaborator_removed",
        Some(target_key_id),
    )
    .await?;
    tx.commit().await?;
    // H5: hint to the removed user, so their clients learn access ended.
    events::publish(
        &state,
        events::EventHint::Membership {
            project_id,
            user_id: target.user_id,
        },
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Change a member's role, owner-only, for the whole user — every active
/// row of the target key's user gets the new role (desktop-client-support
/// slice 3, H3). The owner's role cannot be changed (the owner always has
/// all rights). Audit: `project_collaborator_role_changed`.
async fn update_collaborator_role(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path((project_id, target_key_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<CollaboratorRoleRequest>,
) -> Result<StatusCode, ApiError> {
    let role = MemberRole::parse(&req.role)
        .ok_or_else(|| ApiError::bad_request("role must be view, comment+rate, or edit"))?;
    let mut conn = state.pool.acquire().await?;
    let project = owned_project(&mut conn, key_id, project_id).await?;
    let target = db::find_device_key(&mut conn, target_key_id)
        .await?
        .ok_or_else(|| not_found("collaborator"))?;
    if target.user_id == project.owner_user_id {
        return Err(ApiError::bad_request("the owner's role cannot be changed"));
    }
    // Push-serialization change (design §3, open point 2): same project row
    // lock as pushes, so a role change serializes with in-flight pushes
    // (a push reads its role under the lock).
    let mut tx = conn.begin().await?;
    db::lock_project_row(&mut tx, project_id).await?;
    if db::set_collaborator_role(&mut tx, project_id, target.user_id, role.as_str()).await? == 0 {
        return Err(not_found("collaborator"));
    }
    db::record_audit(
        &mut tx,
        Some(key_id),
        "project_collaborator_role_changed",
        Some(target_key_id),
    )
    .await?;
    tx.commit().await?;
    // H5: hint to the affected user (role changed).
    events::publish(
        &state,
        events::EventHint::Membership {
            project_id,
            user_id: target.user_id,
        },
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Leave a project (desktop-client-support slice 2, H1): a member ends
/// their own membership — all of their user's active rows get `ended_at`.
/// The owner gets 400 (owner access comes from ownership, not membership);
/// non-members get 404. Audit: `project_member_left`.
async fn leave_project(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    let project = member_project(&mut conn, key_id, project_id).await?;
    if project.owner_user_id == key.user_id {
        return Err(ApiError::bad_request(
            "the owner cannot leave their own project",
        ));
    }
    // Push-serialization change (design §3, open point 2): same project row
    // lock as pushes, so leaving serializes with in-flight pushes.
    let mut tx = conn.begin().await?;
    db::lock_project_row(&mut tx, project_id).await?;
    if !db::remove_collaborator(&mut tx, project_id, key_id).await? {
        return Err(not_found("membership"));
    }
    db::record_audit(
        &mut tx,
        Some(key_id),
        "project_member_left",
        Some(project_id),
    )
    .await?;
    tx.commit().await?;
    // H5: hint to the departing user's other streams.
    events::publish(
        &state,
        events::EventHint::Membership {
            project_id,
            user_id: key.user_id,
        },
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Set the authenticated user's display name, used for change attribution
/// snapshots (M4 design §2; COLLAB-03). Up to 100 characters; empty clears.
/// Audit: `display_name_set`.
async fn set_display_name(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Json(req): Json<DisplayNameRequest>,
) -> Result<Json<DisplayNameResponse>, ApiError> {
    if req.display_name.chars().count() > 100 {
        return Err(ApiError::bad_request(
            "display_name must be at most 100 characters",
        ));
    }
    let mut conn = state.pool.acquire().await?;
    let key = authed_key(&mut conn, key_id).await?;
    db::set_user_display_name(&mut conn, key.user_id, &req.display_name).await?;
    db::record_audit(
        &mut conn,
        Some(key_id),
        "display_name_set",
        Some(key.user_id),
    )
    .await?;
    Ok(Json(DisplayNameResponse {
        display_name: req.display_name,
    }))
}

// ---------------------------------------------------------------------------
// M4 collaboration & sync, slice 3 (design §3): change log & sync endpoints.
// ---------------------------------------------------------------------------

/// Maximum changes accepted in one push batch.
const MAX_PUSH_BATCH: usize = 500;
/// Default and maximum pull page size.
const DEFAULT_PULL_LIMIT: i64 = 500;
const MAX_PULL_LIMIT: i64 = 1000;

/// Record types the Hub accepts in change records (design §1 schema
/// comment); payloads remain opaque per record_type + schema_version.
const RECORD_TYPES: [&str; 8] = [
    "photo",
    "comment",
    "rating",
    "color_tag",
    "keyword",
    "metadata_field",
    "edit_graph",
    "project",
];

fn default_schema_version() -> i32 {
    1
}

fn default_pull_limit() -> i64 {
    DEFAULT_PULL_LIMIT
}

#[derive(Deserialize)]
pub struct PushChangesRequest {
    /// The client's last synced cursor; conflict detection compares server
    /// changes newer than this (design §3).
    #[serde(default)]
    base_cursor: i64,
    changes: Vec<PushChange>,
}

#[derive(Deserialize)]
pub struct PushChange {
    /// Client-generated globally unique change id (idempotent push dedup).
    id: Uuid,
    record_id: Uuid,
    record_type: String,
    /// NULL scopes record-level changes (e.g. tombstones).
    field: Option<String>,
    revision: i32,
    /// Author device UTC clock; the Hub stores it unmodified.
    client_timestamp: DateTime<Utc>,
    #[serde(default = "default_schema_version")]
    schema_version: i32,
    /// Opaque, versioned by record_type + schema_version.
    #[serde(default = "empty_object")]
    payload: serde_json::Value,
    #[serde(default)]
    tombstone: bool,
    /// M5 resolution marker (OQ-9): only "overwrite" is valid. When present
    /// AND the change would conflict, the Hub stores it as a resolution
    /// change record instead of rejecting it.
    #[serde(default)]
    resolution: Option<String>,
}

/// Project member role (desktop-client-support slice 3, H3), ordered by
/// capability: view < comment+rate < edit. The project owner always has
/// all rights and is not represented by this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MemberRole {
    View,
    CommentRate,
    Edit,
}

impl MemberRole {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "view" => Some(Self::View),
            "comment+rate" => Some(Self::CommentRate),
            "edit" => Some(Self::Edit),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::CommentRate => "comment+rate",
            Self::Edit => "edit",
        }
    }

    /// Minimum role required to push a record type (H3 capability map).
    /// `comment`, `rating`, `color_tag` need comment+rate; `photo`
    /// (including deletion tombstones), `keyword`, `metadata_field`,
    /// `edit_graph`, `project` need edit. Unknown types are rejected by
    /// validation before this is consulted.
    fn required_for(record_type: &str) -> Option<Self> {
        match record_type {
            "comment" | "rating" | "color_tag" => Some(Self::CommentRate),
            "photo" | "keyword" | "metadata_field" | "edit_graph" | "project" => Some(Self::Edit),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PushResult {
    Accepted {
        id: Uuid,
        seq: i64,
    },
    Duplicate {
        id: Uuid,
    },
    Conflict {
        id: Uuid,
        record_id: Uuid,
        field: Option<String>,
        server_seq: i64,
        server_revision: i32,
        server_author_key_id: Uuid,
    },
    Invalid {
        id: Uuid,
        message: String,
    },
    /// H3: the pusher's role does not allow this record type; the change
    /// is not stored and the rest of the batch still processes.
    Forbidden {
        id: Uuid,
    },
}

#[derive(Serialize)]
pub struct PushChangesResponse {
    results: Vec<PushResult>,
    cursor: i64,
}

#[derive(Serialize)]
pub struct ChangeRecordResponse {
    seq: i64,
    id: Uuid,
    record_id: Uuid,
    record_type: String,
    field: Option<String>,
    revision: i32,
    author_key_id: Uuid,
    author_display_name: String,
    client_timestamp: DateTime<Utc>,
    schema_version: i32,
    payload: serde_json::Value,
    tombstone: bool,
    /// M5 resolution marker (OQ-12): null for ordinary changes,
    /// "overwrite" for resolution change records.
    resolution: Option<String>,
    /// H8: Hub-stamped on accepted photo tombstones from the project's
    /// propagate_file_deletion value at accept time; false for all other
    /// changes. Client-sent values are ignored.
    delete_files: bool,
}

#[derive(Serialize)]
pub struct FileRequestInfo {
    id: Uuid,
    record_id: Uuid,
    file_kind: String,
    requested_by_key_id: Uuid,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct PullChangesResponse {
    changes: Vec<ChangeRecordResponse>,
    cursor: i64,
    /// Open file requests in the project, so a syncing member learns what
    /// files are wanted (populated from slice 4; M4 design §3–§4).
    pending_file_requests: Vec<FileRequestInfo>,
}

#[derive(Deserialize)]
pub struct PullQuery {
    #[serde(default)]
    since: i64,
    #[serde(default = "default_pull_limit")]
    limit: i64,
}

#[derive(Serialize)]
pub struct SnapshotResponse {
    changes: Vec<ChangeRecordResponse>,
    cursor: i64,
}

fn change_response(row: &db::ProjectChangeRow) -> ChangeRecordResponse {
    ChangeRecordResponse {
        seq: row.seq,
        id: row.id,
        record_id: row.record_id,
        record_type: row.record_type.clone(),
        field: row.field.clone(),
        revision: row.revision,
        author_key_id: row.author_key_id,
        author_display_name: row.author_display_name.clone(),
        client_timestamp: row.client_timestamp,
        schema_version: row.schema_version,
        payload: row.payload.clone(),
        tombstone: row.tombstone,
        resolution: row.resolution.clone(),
        delete_files: row.delete_files,
    }
}

fn file_request_info(row: &db::FileRequestRow) -> FileRequestInfo {
    FileRequestInfo {
        id: row.id,
        record_id: row.record_id,
        file_kind: row.file_kind.clone(),
        requested_by_key_id: row.requested_by_key_id,
        created_at: row.created_at,
    }
}

fn validate_push_change(c: &PushChange) -> Result<(), String> {
    if !RECORD_TYPES.contains(&c.record_type.as_str()) {
        return Err(format!(
            "record_type must be one of: {}",
            RECORD_TYPES.join(", ")
        ));
    }
    if let Some(field) = &c.field
        && (field.is_empty() || field.chars().count() > 200)
    {
        return Err("field must be 1-200 characters when present".to_string());
    }
    if c.revision < 1 {
        return Err("revision must be >= 1".to_string());
    }
    if c.schema_version < 1 {
        return Err("schema_version must be >= 1".to_string());
    }
    if let Some(resolution) = &c.resolution
        && resolution != "overwrite"
    {
        return Err("resolution must be \"overwrite\" when present".to_string());
    }
    Ok(())
}

/// Outcome of the pre-insert checks for one pushed change (push phase 1).
enum PushPlan {
    Accept(db::NewProjectChange),
    /// M5 (OQ-9): the change carries the "overwrite" marker AND would
    /// conflict — stored as a resolution change record with the server
    /// info kept for the audit entry.
    AcceptResolution {
        change: db::NewProjectChange,
        server: db::ProjectChangeRow,
    },
    Duplicate(Uuid),
    Conflict {
        id: Uuid,
        record_id: Uuid,
        field: Option<String>,
        server: db::ProjectChangeRow,
    },
    Invalid(Uuid, String),
    /// H3: the pusher's role does not allow this record type.
    Forbidden(Uuid),
}

/// Build the db-layer change record for a pushed change.
fn new_project_change(
    c: &PushChange,
    project_id: Uuid,
    author_key_id: Uuid,
    author_display_name: &str,
    resolution: Option<String>,
    delete_files: bool,
) -> db::NewProjectChange {
    db::NewProjectChange {
        id: c.id,
        project_id,
        record_id: c.record_id,
        record_type: c.record_type.clone(),
        field: c.field.clone(),
        revision: c.revision,
        author_key_id,
        author_display_name: author_display_name.to_string(),
        client_timestamp: c.client_timestamp,
        schema_version: c.schema_version,
        payload: c.payload.clone(),
        tombstone: c.tombstone,
        resolution,
        delete_files,
    }
}

/// Validate, dedup, and conflict-check one pushed change against the
/// pre-push server state (M4 design §3, M5 design §2). Conflicting changes
/// are not stored unless they carry the "overwrite" resolution marker
/// (OQ-9), in which case they are stored as resolution change records.
async fn plan_push_change(
    conn: &mut PgConnection,
    project_id: Uuid,
    base_cursor: i64,
    author_key_id: Uuid,
    author_display_name: &str,
    c: &PushChange,
    caller_role: Option<MemberRole>,
    propagate_file_deletion: bool,
) -> Result<PushPlan, ApiError> {
    if let Err(message) = validate_push_change(c) {
        return Ok(PushPlan::Invalid(c.id, message));
    }
    // H3: the role is checked at push time, so offline changes made
    // before a downgrade are refused; other changes in the batch still
    // process. None = project owner (all rights).
    if let (Some(role), Some(required)) = (caller_role, MemberRole::required_for(&c.record_type)) {
        if role < required {
            return Ok(PushPlan::Forbidden(c.id));
        }
    }
    // H8: the Hub stamps accepted photo tombstones with delete_files from
    // the project's propagate_file_deletion value at this moment; any
    // client-sent value is ignored (PushChange has no such field). All
    // other record types keep false.
    let delete_files = propagate_file_deletion && c.record_type == "photo" && c.tombstone;
    // Idempotent push: a change id that already exists is a retry.
    if db::find_project_change_by_id(conn, c.id).await?.is_some() {
        return Ok(PushPlan::Duplicate(c.id));
    }
    let conflicting = db::find_conflicting_change(
        conn,
        project_id,
        c.record_id,
        c.field.as_deref(),
        base_cursor,
        c.id,
    )
    .await?;
    if let Some(server) = conflicting {
        // M5 (OQ-9): marker + conflict → resolution path. Marker without
        // conflict stores normally (no resolution audit, open point 4).
        if c.resolution.as_deref() == Some("overwrite") {
            return Ok(PushPlan::AcceptResolution {
                change: new_project_change(
                    c,
                    project_id,
                    author_key_id,
                    author_display_name,
                    Some("overwrite".to_string()),
                    delete_files,
                ),
                server,
            });
        }
        return Ok(PushPlan::Conflict {
            id: c.id,
            record_id: c.record_id,
            field: c.field.clone(),
            server,
        });
    }
    Ok(PushPlan::Accept(new_project_change(
        c,
        project_id,
        author_key_id,
        author_display_name,
        None,
        delete_files,
    )))
}

/// Push a batch of change records (M4 design §3, M5 design §2). Per-change
/// results are returned in request order: accepted (with the Hub-assigned
/// seq), duplicate (idempotent retry), conflict (same record+field changed
/// on the server since base_cursor — not stored), or invalid (validation
/// message). A change carrying `"resolution": "overwrite"` that would
/// conflict is stored as a resolution change record instead (M5, OQ-9).
/// Phase 1 checks every change against the pre-push state so changes within
/// one batch never conflict with each other; phase 2 inserts accepted
/// changes in one transaction. Attribution snapshots the author's display
/// name at write time. Conflict detections and overwrite resolutions are
/// audit-logged (M5, OQ-11).
async fn push_changes(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<PushChangesRequest>,
) -> Result<Json<PushChangesResponse>, ApiError> {
    if req.changes.is_empty() || req.changes.len() > MAX_PUSH_BATCH {
        return Err(ApiError::bad_request(format!(
            "changes must contain 1-{MAX_PUSH_BATCH} items"
        )));
    }
    if req.base_cursor < 0 {
        return Err(ApiError::bad_request("base_cursor must be >= 0"));
    }
    let mut conn = state.pool.acquire().await?;
    // Push-serialization change (design §3): the transaction begins first
    // and locks the project row before any conflict check or insert, so all
    // change-log writers of this project serialize and sequence numbers
    // commit in assignment order (a pull can never observe a higher seq
    // while a lower one is uncommitted). Authorization is read under the
    // lock (design §7): a removal or role change that committed before this
    // lock is honored here, and one that comes later waits for this push.
    let mut tx = conn.begin().await?;
    if !db::lock_project_row(&mut tx, project_id).await? {
        return Err(not_found("project"));
    }
    // Authorization before any per-change work (404, no existence leak).
    let project = member_project(&mut tx, key_id, project_id).await?;
    let key = authed_key(&mut tx, key_id).await?;
    // H3: the caller's role is read at push time; the owner has all rights.
    let caller_role = if project.owner_user_id == key.user_id {
        None
    } else {
        let role = db::member_role(&mut tx, project_id, key.user_id)
            .await?
            .ok_or_else(|| ApiError::internal("membership role missing"))?;
        Some(
            MemberRole::parse(&role)
                .ok_or_else(|| ApiError::internal("unknown membership role"))?,
        )
    };
    let display_name = db::find_user_display_name(&mut tx, key.user_id)
        .await?
        .unwrap_or_default();

    let mut plans = Vec::with_capacity(req.changes.len());
    for c in &req.changes {
        plans.push(
            plan_push_change(
                &mut tx,
                project_id,
                req.base_cursor,
                key_id,
                &display_name,
                c,
                caller_role,
                project.propagate_file_deletion,
            )
            .await?,
        );
    }

    let mut results = Vec::with_capacity(plans.len());
    for plan in plans {
        results.push(match plan {
            PushPlan::Accept(change) => {
                match db::insert_project_change(&mut tx, &change).await? {
                    Some(seq) => PushResult::Accepted { id: change.id, seq },
                    // Lost an insert race with an identical retry: dedup.
                    None => PushResult::Duplicate { id: change.id },
                }
            }
            PushPlan::AcceptResolution { change, server } => {
                match db::insert_project_change(&mut tx, &change).await? {
                    Some(seq) => {
                        // M5 audit (OQ-9/OQ-11): the resolution overrode a
                        // detected conflict; log outcome + superseded info.
                        let details = serde_json::json!({
                            "project_id": project_id,
                            "record_id": change.record_id,
                            "field": &change.field,
                            "outcome": "overwrite",
                            "resolver_key_id": key_id,
                            "resolver_display_name": &display_name,
                            "resolved_change_id": change.id,
                            "resolved_seq": seq,
                            "superseded_server_seq": server.seq,
                            "superseded_server_revision": server.revision,
                            "superseded_server_author_key_id": server.author_key_id,
                        });
                        db::record_audit_with_details(
                            &mut tx,
                            Some(key_id),
                            "conflict.resolve",
                            Some(project_id),
                            &details,
                        )
                        .await?;
                        PushResult::Accepted { id: change.id, seq }
                    }
                    // Lost an insert race with an identical retry: dedup.
                    None => PushResult::Duplicate { id: change.id },
                }
            }
            PushPlan::Duplicate(id) => PushResult::Duplicate { id },
            PushPlan::Conflict {
                id,
                record_id,
                field,
                server,
            } => {
                // M5 audit (OQ-11): log the detection so the audit log
                // lists every conflict, not only resolved ones.
                let details = serde_json::json!({
                    "project_id": project_id,
                    "record_id": record_id,
                    "field": &field,
                    "rejected_change_id": id,
                    "server_seq": server.seq,
                    "server_revision": server.revision,
                    "server_author_key_id": server.author_key_id,
                    "reporter_display_name": &display_name,
                });
                db::record_audit_with_details(
                    &mut tx,
                    Some(key_id),
                    "conflict.detected",
                    Some(project_id),
                    &details,
                )
                .await?;
                PushResult::Conflict {
                    id,
                    record_id,
                    field,
                    server_seq: server.seq,
                    server_revision: server.revision,
                    server_author_key_id: server.author_key_id,
                }
            }
            PushPlan::Invalid(id, message) => PushResult::Invalid { id, message },
            PushPlan::Forbidden(id) => PushResult::Forbidden { id },
        });
    }
    tx.commit().await?;
    let cursor = db::max_project_change_seq(&mut conn, project_id).await?;
    // Notify open streams when the log actually grew (design §4); hints are
    // best-effort and carry no payloads.
    if results
        .iter()
        .any(|r| matches!(r, PushResult::Accepted { .. }))
    {
        events::publish_hint(&state, project_id, cursor);
    }
    Ok(Json(PushChangesResponse { results, cursor }))
}

/// Pull changes newer than the client's cursor, in delivery (seq) order
/// (M4 design §3). The client advances its cursor only after applying;
/// interrupted syncs resume from the last consistent cursor. The response
/// also surfaces the project's pending file requests (slice 4).
async fn pull_changes(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
    Query(query): Query<PullQuery>,
) -> Result<Json<PullChangesResponse>, ApiError> {
    if query.since < 0 || query.limit < 1 || query.limit > MAX_PULL_LIMIT {
        return Err(ApiError::bad_request(format!(
            "since must be >= 0 and limit 1-{MAX_PULL_LIMIT}"
        )));
    }
    let mut conn = state.pool.acquire().await?;
    member_project(&mut conn, key_id, project_id).await?;
    let rows =
        db::list_project_changes_since(&mut conn, project_id, query.since, query.limit).await?;
    let cursor = rows.last().map(|r| r.seq).unwrap_or(query.since);
    let pending = db::list_pending_file_requests(&mut conn, project_id).await?;
    Ok(Json(PullChangesResponse {
        changes: rows.iter().map(change_response).collect(),
        cursor,
        pending_file_requests: pending.iter().map(file_request_info).collect(),
    }))
}

/// Baseline sync (M4 design §3): the complete change log plus the current
/// cursor, for a client's first sync. The client folds the log into full
/// project state. Returned in one response; paging through very large logs
/// works via repeated pull calls, and Hub-side log compaction is a deferred
/// open point (design §3).
async fn get_project_snapshot(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
) -> Result<Json<SnapshotResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    member_project(&mut conn, key_id, project_id).await?;
    let rows = db::list_project_changes_since(&mut conn, project_id, 0, i64::MAX).await?;
    let cursor = db::max_project_change_seq(&mut conn, project_id).await?;
    Ok(Json(SnapshotResponse {
        changes: rows.iter().map(change_response).collect(),
        cursor,
    }))
}

// ---------------------------------------------------------------------------
// M4 collaboration & sync, slice 4 (design §4): store-and-forward file
// requests. Flow: requester creates a pending request → the pull response
// surfaces it to syncing members → any member holding the file uploads it
// (relay copy under `relay/`) → the requester downloads it → the relay copy
// is deleted. Queued until a holder comes online (OQ-8); collaborators-only
// authorization (OQ-8); requester-only download.
// ---------------------------------------------------------------------------

fn default_file_kind() -> String {
    "original".to_string()
}

#[derive(Deserialize)]
pub struct FileRequestCreateRequest {
    record_id: Uuid,
    #[serde(default = "default_file_kind")]
    file_kind: String,
}

#[derive(Serialize)]
pub struct FileRequestStatusResponse {
    id: Uuid,
    project_id: Uuid,
    record_id: Uuid,
    file_kind: String,
    status: String,
    requested_by_key_id: Uuid,
    created_at: DateTime<Utc>,
    ready_at: Option<DateTime<Utc>>,
    delivered_at: Option<DateTime<Utc>>,
}

fn file_request_status_response(row: &db::FileRequestRow) -> FileRequestStatusResponse {
    FileRequestStatusResponse {
        id: row.id,
        project_id: row.project_id,
        record_id: row.record_id,
        file_kind: row.file_kind.clone(),
        status: row.status.clone(),
        requested_by_key_id: row.requested_by_key_id,
        created_at: row.created_at,
        ready_at: row.ready_at,
        delivered_at: row.delivered_at,
    }
}

/// Load a file request only if the key may see it: the requester or the
/// project owner; everything else is a 404 (no existence leak).
async fn visible_file_request(
    conn: &mut PgConnection,
    key_id: Uuid,
    request_id: Uuid,
) -> Result<db::FileRequestRow, ApiError> {
    let request = db::find_file_request(conn, request_id)
        .await?
        .ok_or_else(|| not_found("file request"))?;
    if request.requested_by_key_id == key_id
        || db::is_project_owner(conn, request.project_id, key_id).await?
    {
        Ok(request)
    } else {
        Err(not_found("file request"))
    }
}

/// Create a file request (status `pending`); project members only
/// (OQ-8a). The request queues until a member holding the file syncs and
/// uploads it (OQ-8c). Audit: `file_request_created`.
async fn create_file_request(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<FileRequestCreateRequest>,
) -> Result<(StatusCode, Json<FileRequestStatusResponse>), ApiError> {
    if !matches!(req.file_kind.as_str(), "original" | "rendition") {
        return Err(ApiError::bad_request(
            "file_kind must be original or rendition",
        ));
    }
    let mut conn = state.pool.acquire().await?;
    // Active-key check (the row itself is not needed here).
    authed_key(&mut conn, key_id).await?;
    member_project(&mut conn, key_id, project_id).await?;
    let id = db::create_file_request(&mut conn, project_id, req.record_id, &req.file_kind, key_id)
        .await?;
    db::record_audit(&mut conn, Some(key_id), "file_request_created", Some(id)).await?;
    // H5/H11: hint to the members with the edit role, excluding only the
    // requesting key — the requester's other keys ARE notified.
    events::publish(
        &state,
        events::EventHint::FileRequested {
            project_id,
            request_id: id,
            requester_key_id: key_id,
        },
    );
    let row = db::find_file_request(&mut conn, id)
        .await?
        .ok_or_else(|| ApiError::internal("file request vanished after insert"))?;
    Ok((
        StatusCode::CREATED,
        Json(file_request_status_response(&row)),
    ))
}

/// File request status; requester or project owner only.
async fn get_file_request(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(request_id): Path<Uuid>,
) -> Result<Json<FileRequestStatusResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let request = visible_file_request(&mut conn, key_id, request_id).await?;
    Ok(Json(file_request_status_response(&request)))
}

/// Fulfill a pending file request: any project member holding the file
/// uploads the bytes; the Hub stores the relay copy and marks the request
/// ready (M4 design §4). Size-capped by `max_file_relay_bytes` (413).
/// Uploading requires the **edit** role (desktop-client-support slice 3,
/// H3); the owner has all rights. Audit: `file_request_fulfilled`.
async fn upload_file_request_file(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(request_id): Path<Uuid>,
    body: axum::body::Bytes,
) -> Result<Json<FileRequestStatusResponse>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let request = db::find_file_request(&mut conn, request_id)
        .await?
        .ok_or_else(|| not_found("file request"))?;
    // Authorization before validation (404, no existence leak).
    let project = member_project(&mut conn, key_id, request.project_id).await?;
    // H3: fulfilling a request (uploading bytes) requires the edit role.
    let key = authed_key(&mut conn, key_id).await?;
    if project.owner_user_id != key.user_id {
        let role = db::member_role(&mut conn, request.project_id, key.user_id)
            .await?
            .ok_or_else(|| ApiError::internal("membership role missing"))?;
        if MemberRole::parse(&role) != Some(MemberRole::Edit) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "uploading files requires the edit role",
            ));
        }
    }
    if request.status != "pending" {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "not_pending",
            "file request is not pending",
        ));
    }
    if body.is_empty() {
        return Err(ApiError::bad_request("empty file body"));
    }
    if body.len() > state.max_file_relay_bytes {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!(
                "file exceeds the {} byte relay limit",
                state.max_file_relay_bytes
            ),
        ));
    }
    let relay = lumenark_hub_storage::relay_key(request_id);
    state.store.put(&relay, &body).await.map_err(|err| {
        eprintln!("lumenark-hub: storage error: {err}");
        ApiError::internal("storage error")
    })?;
    if !db::mark_file_request_ready(&mut conn, request_id).await? {
        // Lost a race with another fulfillment or a cancellation; purge
        // the orphaned relay copy.
        let _ = state.store.delete(&relay).await;
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "not_pending",
            "file request is not pending",
        ));
    }
    db::record_audit(
        &mut conn,
        Some(key_id),
        "file_request_fulfilled",
        Some(request_id),
    )
    .await?;
    // H5: hint to the requester's user only, so their client can pull.
    if let Some(requester) = db::find_device_key(&mut conn, request.requested_by_key_id).await? {
        events::publish(
            &state,
            events::EventHint::FileReady {
                project_id: request.project_id,
                request_id,
                requester_user_id: requester.user_id,
            },
        );
    }
    let row = db::find_file_request(&mut conn, request_id)
        .await?
        .ok_or_else(|| ApiError::internal("file request vanished after update"))?;
    Ok(Json(file_request_status_response(&row)))
}

/// Download a fulfilled file request: **requester key only** (M4 design
/// §4); 409 while pending, 404 once delivered or cancelled. Marks the
/// request delivered and deletes the relay copy after reading (a purge
/// failure is logged, not fatal — the bytes are already in hand). Audit:
/// `file_request_delivered`.
async fn download_file_request_file(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(request_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let request = db::find_file_request(&mut conn, request_id)
        .await?
        .ok_or_else(|| not_found("file request"))?;
    if request.requested_by_key_id != key_id {
        return Err(not_found("file request"));
    }
    match request.status.as_str() {
        "pending" => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "not_ready",
                "file is not ready yet",
            ));
        }
        "ready" => {}
        _ => return Err(not_found("file")),
    }
    let relay = lumenark_hub_storage::relay_key(request_id);
    let bytes = state
        .store
        .get(&relay)
        .await
        .map_err(|err| {
            eprintln!("lumenark-hub: storage error: {err}");
            ApiError::internal("storage error")
        })?
        .ok_or_else(|| ApiError::internal("relay copy missing for ready request"))?;
    db::mark_file_request_delivered(&mut conn, request_id).await?;
    if let Err(err) = state.store.delete(&relay).await {
        eprintln!("lumenark-hub: relay purge error for file request {request_id}: {err}");
    }
    db::record_audit(
        &mut conn,
        Some(key_id),
        "file_request_delivered",
        Some(request_id),
    )
    .await?;
    Ok((
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response())
}

/// Cancel a pending or ready file request (requester or project owner) and
/// purge any relay copy. Audit: `file_request_cancelled`.
async fn cancel_file_request(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(request_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    visible_file_request(&mut conn, key_id, request_id).await?;
    if !db::cancel_file_request(&mut conn, request_id).await? {
        return Err(not_found("file request"));
    }
    if let Err(err) = state
        .store
        .delete(&lumenark_hub_storage::relay_key(request_id))
        .await
    {
        eprintln!("lumenark-hub: relay purge error for file request {request_id}: {err}");
    }
    db::record_audit(
        &mut conn,
        Some(key_id),
        "file_request_cancelled",
        Some(request_id),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// M5 collaboration & sync, slice 2 (design §3–§4): outcome-report endpoint
// and the project-scoped audit view.
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct ResolutionReportRequest {
    record_id: Uuid,
    /// NULL scopes record-level reports, mirroring change records.
    field: Option<String>,
    /// "load_from_server" | "stay_out_of_sync". Overwrites are NOT
    /// accepted here — they go through the push marker (OQ-9) so storage
    /// and audit stay atomic.
    outcome: String,
    /// Optional client cursor, copied into the audit details for context.
    base_cursor: Option<i64>,
}

/// Report a non-storing resolution outcome (M5 design §3, OQ-10): "load
/// from server" or "stay out of sync". Writes only a conflict.resolve
/// audit entry — no change record is created and nothing propagates (the
/// server version already propagated; deferred changes stay local,
/// OQ-13). Members only; authorization before validation.
/// Audit: `conflict.resolve`.
async fn report_resolution(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<ResolutionReportRequest>,
) -> Result<StatusCode, ApiError> {
    let mut conn = state.pool.acquire().await?;
    member_project(&mut conn, key_id, project_id).await?;
    if !matches!(
        req.outcome.as_str(),
        "load_from_server" | "stay_out_of_sync"
    ) {
        return Err(ApiError::bad_request(
            "outcome must be load_from_server or stay_out_of_sync (overwrite resolutions go through the push marker)",
        ));
    }
    if let Some(field) = &req.field
        && (field.is_empty() || field.chars().count() > 200)
    {
        return Err(ApiError::bad_request(
            "field must be 1-200 characters when present",
        ));
    }
    if let Some(cursor) = req.base_cursor
        && cursor < 0
    {
        return Err(ApiError::bad_request("base_cursor must be >= 0"));
    }
    let key = authed_key(&mut conn, key_id).await?;
    let display_name = db::find_user_display_name(&mut conn, key.user_id)
        .await?
        .unwrap_or_default();
    let mut details = serde_json::json!({
        "project_id": project_id,
        "record_id": req.record_id,
        "field": &req.field,
        "outcome": &req.outcome,
        "resolver_key_id": key_id,
        "resolver_display_name": &display_name,
    });
    if let Some(cursor) = req.base_cursor {
        details["base_cursor"] = serde_json::Value::from(cursor);
    }
    db::record_audit_with_details(
        &mut conn,
        Some(key_id),
        "conflict.resolve",
        Some(project_id),
        &details,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Project-scoped audit view (M5 design §4, approved open point 1):
/// members only. Lists the project's audit entries — lifecycle actions
/// plus conflict detections and resolutions — newest first, same row
/// shape as the global audit endpoint.
async fn get_project_audit(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Vec<db::AuditRow>>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    member_project(&mut conn, key_id, project_id).await?;
    let rows = db::list_project_audit(&mut conn, project_id, 100).await?;
    Ok(Json(rows))
}
