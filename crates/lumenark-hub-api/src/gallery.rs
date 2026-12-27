//! Public web gallery (M2 design §4–§5, ADR-009): share-link resolution,
//! server-rendered grid and detail views (maud templates), and rendition
//! serving with immutable caching. Guests arrive via `/s/{token}` links;
//! no signatures — the link token is the only credential.

use axum::Router;
use axum::body::Body;
use axum::extract::{
    ConnectInfo, Extension, FromRequest, OriginalUri, Path, Query, Request, State,
};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Json};
use chrono::Utc;
use lumenark_hub_db as db;
use maud::{DOCTYPE, Html as MaudHtml, html};
use serde::Deserialize;
use sqlx::PgConnection;
use std::future::Future;
use std::net::SocketAddr;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;
use crate::routes::not_found;

/// Share context resolved by the middleware and stored in request
/// extensions: the share row plus the link token (needed to build links;
/// only the hash is stored in the database).
#[derive(Clone)]
pub struct GalleryShare {
    pub share: db::ShareRow,
    pub token: String,
}

/// Extract the share token from the request path. Works with both the
/// original URI (`/s/{token}/...`) and the nest-stripped URI.
fn token_from_path(path: &str) -> &str {
    let rest = path.strip_prefix("/s/").unwrap_or(path);
    rest.trim_start_matches('/').split('/').next().unwrap_or("")
}

/// Resolve the share for a gallery request (M2 design §4): unknown and
/// revoked shares are 404 (no existence leak), expired shares are 410.
pub async fn share_middleware(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    // Extract the token before any await: a &Request held across an await
    // would make the future !Send (axum's Body is not Sync).
    let path = request
        .extensions()
        .get::<OriginalUri>()
        .map(|original| original.0.path().to_string())
        .unwrap_or_else(|| request.uri().path().to_string());
    let token = token_from_path(&path).to_string();
    match resolve_share(&state, token).await {
        Ok(ctx) => {
            request.extensions_mut().insert(ctx);
            next.run(request).await
        }
        Err(err) => err.into_response(),
    }
}

async fn resolve_share(state: &AppState, token: String) -> Result<GalleryShare, ApiError> {
    if token.is_empty() {
        return Err(not_found("share"));
    }
    let token_hash = lumenark_hub_core::sha256_bytes(token.as_bytes());
    let mut conn = state.pool.acquire().await?;
    let share = db::find_share_by_token_hash(&mut conn, &token_hash)
        .await?
        .ok_or_else(|| not_found("share"))?;
    if share.revoked_at.is_some() {
        return Err(not_found("share"));
    }
    if share.expires_at <= Utc::now() {
        return Err(ApiError::new(
            StatusCode::GONE,
            "share_expired",
            "share link has expired",
        ));
    }
    Ok(GalleryShare { share, token })
}

pub fn router(state: AppState) -> Router {
    // Contribution routes get their own stricter limiter (IP + token)
    // inside the sub-router, before the share middleware layers below.
    let contributions = Router::new()
        .route("/{token}/photos/{photo_id}/comments", post(add_comment))
        .route("/{token}/photos/{photo_id}/ratings", post(add_rating))
        .route("/{token}/photos/{photo_id}/color-tags", post(add_color_tag))
        .route(
            "/{token}/photos/{photo_id}/comments/{comment_id}/edit",
            post(edit_comment),
        )
        .route(
            "/{token}/photos/{photo_id}/comments/{comment_id}/delete",
            post(delete_comment),
        )
        .route(
            "/{token}/photos/{photo_id}/ratings/{rating_id}/delete",
            post(delete_rating),
        )
        .route(
            "/{token}/photos/{photo_id}/color-tags/{tag_id}/delete",
            post(delete_color_tag),
        )
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            contribution_rate_limit,
        ));
    Router::new()
        .route("/{token}", get(grid))
        .route("/{token}/photos/{photo_id}", get(detail))
        .route("/{token}/renditions/{file}", get(serve_rendition))
        .merge(contributions)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            share_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::rate_limit,
        ))
        .with_state(state)
}

#[derive(Deserialize)]
pub struct PageQuery {
    page: Option<usize>,
}

async fn grid(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Query(query): Query<PageQuery>,
) -> Result<Html<String>, ApiError> {
    let page = query.page.unwrap_or(1).max(1);
    let page_size = state.gallery_page_size;
    let mut conn = state.pool.acquire().await?;
    let total = db::count_gallery_photos(&mut conn, ctx.share.collection_id).await?;
    let total_pages = ((total + page_size as i64 - 1) / page_size as i64).max(1);
    let offset = page.saturating_sub(1).saturating_mul(page_size) as i64;
    let photos =
        db::list_gallery_page(&mut conn, ctx.share.collection_id, page_size as i64, offset).await?;
    let collection = db::find_collection(&mut conn, ctx.share.collection_id)
        .await?
        .ok_or_else(|| ApiError::internal("collection vanished"))?;
    Ok(Html(
        grid_page(
            &collection.name,
            &ctx.token,
            &photos,
            page,
            total_pages,
            total,
        )
        .into_string(),
    ))
}

async fn detail(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    // The route pattern has two parameters ({token} and {photo_id}); the
    // token is already resolved by the middleware, so it is ignored here.
    Path((_, photo_id)): Path<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<Html<String>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let guest_author = guest_author_if_session(&mut conn, &ctx, &headers).await?;
    let photo = db::find_photo(&mut conn, photo_id)
        .await?
        .filter(|p| p.collection_id == ctx.share.collection_id && p.removed_at.is_none())
        .ok_or_else(|| not_found("photo"))?;
    let rendition = match db::find_rendition(&mut conn, photo_id, "webp").await? {
        Some(rendition) => rendition,
        None => db::find_rendition(&mut conn, photo_id, "jpeg")
            .await?
            .ok_or_else(|| not_found("photo"))?,
    };
    let comments = db::list_comments(&mut conn, ctx.share.id, photo_id).await?;
    let collection = db::find_collection(&mut conn, ctx.share.collection_id)
        .await?
        .ok_or_else(|| ApiError::internal("collection vanished"))?;
    let metadata = lumenark_hub_core::filter_metadata(
        &photo.metadata,
        &ctx.share.metadata_visibility,
        ctx.share.allow_location,
    );
    Ok(Html(
        detail_page(
            &collection.name,
            &ctx,
            &photo,
            &rendition,
            &metadata,
            &comments,
            guest_author.as_deref(),
        )
        .into_string(),
    ))
}

/// Query parameters of `GET /s/{token}/renditions/{file}` (H6): `v` is the
/// content version embedded in gallery links.
#[derive(Deserialize)]
struct RenditionVersionQuery {
    v: Option<String>,
}

async fn serve_rendition(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, file)): Path<(String, String)>,
    Query(params): Query<RenditionVersionQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (photo_id_str, format) = file
        .rsplit_once('.')
        .ok_or_else(|| not_found("rendition"))?;
    let photo_id = Uuid::parse_str(photo_id_str).map_err(|_| not_found("rendition"))?;
    if !matches!(format, "jpeg" | "webp") {
        return Err(not_found("rendition"));
    }
    let mut conn = state.pool.acquire().await?;
    let photo = db::find_photo(&mut conn, photo_id)
        .await?
        .filter(|p| p.collection_id == ctx.share.collection_id && p.removed_at.is_none())
        .ok_or_else(|| not_found("rendition"))?;
    let rendition = db::find_rendition(&mut conn, photo.id, format)
        .await?
        .ok_or_else(|| not_found("rendition"))?;

    // H6: rendition URLs carry `?v=<first 16 hex of the sha256>`. Only the
    // current value gets the year-long immutable cache; anything else
    // (including no `v` at all) gets `no-cache`, so links embedded before a
    // replacement still work and pick up the new picture.
    let cache_control = match params.v.as_deref() {
        Some(v) if v == &rendition.sha256[..16] => "public, max-age=31536000, immutable",
        _ => "no-cache",
    };

    let etag = format!("\"{}\"", rendition.sha256);
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').any(|tag| tag.trim() == etag.as_str()))
        .unwrap_or(false);
    if not_modified {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::CACHE_CONTROL, cache_control)
            .header(header::ETAG, &etag)
            .body(Body::empty())
            .map_err(|_| ApiError::internal("response build failed"));
    }

    let bytes = state
        .store
        .get(&rendition.storage_key)
        .await
        .map_err(|err| {
            eprintln!("lumenark-hub: storage error: {err}");
            ApiError::internal("storage error")
        })?
        .ok_or_else(|| not_found("rendition"))?;
    let content_type = if format == "jpeg" {
        "image/jpeg"
    } else {
        "image/webp"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::ETAG, &etag)
        .body(Body::from(bytes))
        .map_err(|_| ApiError::internal("response build failed"))
}

// ---------------------------------------------------------------------------
// Templates (maud; ADR-009). All interpolated values are escaped by default.
// ---------------------------------------------------------------------------

/// Inline stylesheet: system fonts, visible focus outlines, and colors
/// meeting WCAG AA contrast (body #1c1c1e on #ffffff ≈ 16:1, links #0b43ce
/// on #ffffff ≈ 7:1, muted #5c5c60 on #ffffff ≈ 6:1).
const STYLE: &str = r#"
body { font-family: system-ui, sans-serif; margin: 0; color: #1c1c1e; background: #ffffff; line-height: 1.5; }
main { max-width: 1100px; margin: 0 auto; padding: 1rem; }
a { color: #0b43ce; }
a:focus-visible, button:focus-visible, input:focus-visible, textarea:focus-visible { outline: 3px solid #0b43ce; outline-offset: 2px; }
.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 0.75rem; list-style: none; padding: 0; }
.grid img { width: 100%; height: auto; display: block; border-radius: 4px; background: #f0f0f2; }
.pagination { display: flex; gap: 1rem; align-items: center; margin: 1rem 0; }
.detail img { max-width: 100%; height: auto; }
table.metadata { border-collapse: collapse; margin: 1rem 0; }
table.metadata th, table.metadata td { text-align: left; padding: 0.25rem 0.75rem 0.25rem 0; vertical-align: top; }
.comments { list-style: none; padding: 0; }
.comments li { border-top: 1px solid #d8d8dc; padding: 0.5rem 0; }
.muted { color: #5c5c60; }
form.contribution { margin: 1rem 0; padding: 0.75rem; border: 1px solid #d8d8dc; border-radius: 4px; }
label { display: block; margin: 0.5rem 0 0.25rem; }
input, textarea { padding: 0.4rem; max-width: 100%; }
"#;

fn layout(title: &str, body: MaudHtml) -> MaudHtml {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) }
                style { (MaudHtml::from_already_escaped(STYLE.to_string())) }
            }
            body { (body) }
        }
    }
}

fn grid_page(
    collection_name: &str,
    token: &str,
    photos: &[db::GalleryPhotoRow],
    page: usize,
    total_pages: i64,
    total: i64,
) -> MaudHtml {
    layout(
        &format!("{collection_name} — Lumenark Hub"),
        html! {
            main {
                h1 { (collection_name) }
                p.muted { (format!("{total} photo(s)")) }
                (pagination(token, page, total_pages))
                ul.grid {
                    @for (index, photo) in photos.iter().enumerate() {
                        li {
                            a href=(format!("/s/{token}/photos/{}", photo.id)) {
                                img src=(format!("/s/{token}/renditions/{}.{}?v={}", photo.id, photo.format, &photo.sha256[..16]))
                                    alt=(alt_text(photo, index, total))
                                    loading="lazy"
                                    width=(photo.width)
                                    height=(photo.height);
                            }
                        }
                    }
                }
                (pagination(token, page, total_pages))
            }
        },
    )
}

fn alt_text(photo: &db::GalleryPhotoRow, index: usize, total: i64) -> String {
    let title = photo.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    let caption = photo.caption.trim();
    if !caption.is_empty() {
        return caption.to_string();
    }
    format!("Photo {} of {total}", index + 1)
}

fn pagination(token: &str, page: usize, total_pages: i64) -> MaudHtml {
    if total_pages <= 1 {
        return html! {};
    }
    html! {
        nav.pagination aria-label="Pages" {
            @if page > 1 {
                a href=(format!("/s/{token}?page={}", page - 1)) { "← Newer" }
            }
            span.muted { (format!("Page {page} of {total_pages}")) }
            @if (page as i64) < total_pages {
                a href=(format!("/s/{token}?page={}", page + 1)) { "Older →" }
            }
        }
    }
}

fn detail_page(
    collection_name: &str,
    ctx: &GalleryShare,
    photo: &db::PhotoRow,
    rendition: &db::RenditionRow,
    metadata: &serde_json::Value,
    comments: &[db::CommentRow],
    guest_author: Option<&str>,
) -> MaudHtml {
    let token = &ctx.token;
    let title = if photo.title.trim().is_empty() {
        "Photo"
    } else {
        photo.title.trim()
    };
    layout(
        &format!("{title} — {collection_name}"),
        html! {
            main.detail {
                p { a href=(format!("/s/{token}")) { "← Back to gallery" } }
                h1 { (title) }
                img src=(format!("/s/{token}/renditions/{}.{}?v={}", photo.id, rendition.format, &rendition.sha256[..16]))
                    alt=(alt_text_photo(photo))
                    width=(rendition.width)
                    height=(rendition.height);
                table.metadata {
                    @if !photo.title.trim().is_empty() {
                        tr { th { "Title" } td { (photo.title.trim()) } }
                    }
                    @if !photo.caption.trim().is_empty() {
                        tr { th { "Caption" } td { (photo.caption.trim()) } }
                    }
                    @if let Some(captured) = photo.capture_time {
                        tr {
                            th { "Captured" }
                            td { (captured.format("%Y-%m-%d %H:%M UTC").to_string()) }
                        }
                    }
                    @for (key, value) in metadata_fields(metadata) {
                        tr { th { (key) } td { (value) } }
                    }
                }
                h2 { "Comments" }
                @if comments.is_empty() {
                    p.muted { "No comments yet." }
                } @else {
                    ol.comments {
                        @for comment in comments {
                            li {
                                strong { (comment.author_name.as_str()) }
                                span.muted {
                                    (format!(" — {}", comment.created_at.format("%Y-%m-%d %H:%M UTC")))
                                }
                                p { (comment.body.as_str()) }
                                @if guest_author == Some(comment.author_name.as_str()) {
                                    form.contribution method="post" action=(format!(
                                        "/s/{token}/photos/{}/comments/{}/edit",
                                        photo.id, comment.id
                                    )) {
                                        label { "Edit your comment" }
                                        textarea name="body" maxlength="2000" required {
                                            (comment.body.as_str())
                                        }
                                        button type="submit" { "Save edit" }
                                    }
                                    form.contribution method="post" action=(format!(
                                        "/s/{token}/photos/{}/comments/{}/delete",
                                        photo.id, comment.id
                                    )) {
                                        button type="submit" { "Delete my comment" }
                                    }
                                }
                            }
                        }
                    }
                }
                (contribution_forms(ctx, photo.id))
            }
        },
    )
}

fn alt_text_photo(photo: &db::PhotoRow) -> String {
    let title = photo.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    let caption = photo.caption.trim();
    if !caption.is_empty() {
        return caption.to_string();
    }
    "Photo".to_string()
}

/// Flatten the filtered metadata object into display rows.
fn metadata_fields(metadata: &serde_json::Value) -> Vec<(String, String)> {
    let Some(obj) = metadata.as_object() else {
        return Vec::new();
    };
    obj.iter()
        .map(|(key, value)| {
            let rendered = match value {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            (key.clone(), rendered)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Guest contributions (M2 design §6): comments, ratings, color tags with
// server-side tier enforcement and a display-name prompt.
// ---------------------------------------------------------------------------

/// Stricter rate limiting for guest contribution routes, keyed by client
/// IP + share token (M2 design §8).
pub async fn contribution_rate_limit(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let path = request
        .extensions()
        .get::<OriginalUri>()
        .map(|original| original.0.path().to_string())
        .unwrap_or_else(|| request.uri().path().to_string());
    let key = format!("{ip}:{}", token_from_path(&path));
    match state.contribution_limiter.check_key(&key) {
        Ok(_) => next.run(request).await,
        Err(_) => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many requests",
        )
        .into_response(),
    }
}

/// Enforce the share's permission tier server-side on every contribution
/// request — the UI gating is only a convenience (M2 design §6).
fn require_tier(ctx: &GalleryShare, allowed: &[&str]) -> Result<(), ApiError> {
    if allowed.contains(&ctx.share.tier.as_str()) {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!("share tier '{}' does not allow this action", ctx.share.tier),
        ))
    }
}

/// Validate a guest display name (the "ask the name" prompt): 1-80 chars.
fn valid_author_name(name: &str) -> Result<&str, ApiError> {
    let trimmed = name.trim();
    let len = trimmed.chars().count();
    if len == 0 || len > 80 {
        Err(ApiError::bad_request("author_name must be 1-80 characters"))
    } else {
        Ok(trimmed)
    }
}

/// Verify the photo belongs to the share's collection (404 otherwise).
async fn ensure_photo_in_share(
    conn: &mut PgConnection,
    ctx: &GalleryShare,
    photo_id: Uuid,
) -> Result<(), ApiError> {
    // Soft-removed photos 404 everywhere in the gallery, including all
    // contribution endpoints (M3 design §5).
    db::find_photo(conn, photo_id)
        .await?
        .filter(|p| p.collection_id == ctx.share.collection_id && p.removed_at.is_none())
        .ok_or_else(|| not_found("photo"))?;
    Ok(())
}

#[derive(Deserialize)]
pub struct CommentRequest {
    author_name: String,
    body: String,
}

#[derive(Deserialize)]
pub struct RatingRequest {
    author_name: String,
    value: i64,
}

#[derive(Deserialize)]
pub struct ColorTagRequest {
    author_name: String,
    color: String,
}

/// Contribution payload extracted from either a JSON body (API clients) or
/// a form-encoded body (the server-rendered browser forms, no JavaScript).
struct ContributionPayload<T>(T);

impl<T> FromRequest<AppState> for ContributionPayload<T>
where
    T: serde::de::DeserializeOwned,
{
    type Rejection = ApiError;

    fn from_request(
        req: Request,
        state: &AppState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let is_json = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.starts_with("application/json"))
            .unwrap_or(false);
        async move {
            if is_json {
                Json::<T>::from_request(req, state)
                    .await
                    .map(|Json(value)| Self(value))
                    .map_err(|_| ApiError::bad_request("invalid JSON body"))
            } else {
                Form::<T>::from_request(req, state)
                    .await
                    .map(|Form(value)| Self(value))
                    .map_err(|_| ApiError::bad_request("invalid form body"))
            }
        }
    }
}

/// H5: hint the share owner's user that a guest contributed to the share.
/// The hint carries no content; the owner's client pulls the authoritative
/// contribution list. Best effort: a lookup failure just skips the hint.
async fn publish_feedback(state: &AppState, conn: &mut PgConnection, ctx: &GalleryShare) {
    if let Ok(Some(collection)) = db::find_collection(conn, ctx.share.collection_id).await {
        crate::events::publish(
            state,
            crate::events::EventHint::Feedback {
                share_id: ctx.share.id,
                owner_user_id: collection.owner_user_id,
            },
        );
    }
}

async fn add_comment(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id)): Path<(String, Uuid)>,
    headers: HeaderMap,
    ContributionPayload(req): ContributionPayload<CommentRequest>,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment", "comment+rate"])?;
    let author = valid_author_name(&req.author_name)?;
    let body = req.body.trim();
    let body_len = body.chars().count();
    if body_len == 0 || body_len > 2000 {
        return Err(ApiError::bad_request("body must be 1-2000 characters"));
    }
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let session = resolve_guest_session(&mut conn, &ctx, &headers, author).await?;
    let id = db::add_comment(
        &mut conn,
        ctx.share.id,
        photo_id,
        session.author_name(),
        body,
    )
    .await?;
    db::record_audit(&mut conn, None, "comment.add", Some(id)).await?;
    publish_feedback(&state, &mut conn, &ctx).await;
    let response = contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "id": id }),
        StatusCode::CREATED,
    );
    Ok(with_guest_cookie(response, &ctx, session.issued_secret()))
}

async fn add_rating(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id)): Path<(String, Uuid)>,
    headers: HeaderMap,
    ContributionPayload(req): ContributionPayload<RatingRequest>,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment+rate"])?;
    let author = valid_author_name(&req.author_name)?;
    if !(1..=5).contains(&req.value) {
        return Err(ApiError::bad_request("value must be 1-5"));
    }
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let session = resolve_guest_session(&mut conn, &ctx, &headers, author).await?;
    let row = db::upsert_rating(
        &mut conn,
        ctx.share.id,
        photo_id,
        session.author_name(),
        req.value as i32,
    )
    .await?;
    db::record_audit(&mut conn, None, "rating.set", Some(photo_id)).await?;
    publish_feedback(&state, &mut conn, &ctx).await;
    let response = contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "value": row.value, "revision": row.revision }),
        StatusCode::OK,
    );
    Ok(with_guest_cookie(response, &ctx, session.issued_secret()))
}

async fn add_color_tag(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id)): Path<(String, Uuid)>,
    headers: HeaderMap,
    ContributionPayload(req): ContributionPayload<ColorTagRequest>,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment+rate"])?;
    let author = valid_author_name(&req.author_name)?;
    let color = req.color.trim();
    if !lumenark_hub_core::is_valid_color_tag(color) {
        return Err(ApiError::bad_request(format!(
            "color must be one of: {}",
            lumenark_hub_core::COLOR_TAG_PALETTE.join(", ")
        )));
    }
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let session = resolve_guest_session(&mut conn, &ctx, &headers, author).await?;
    let row = db::upsert_color_tag(
        &mut conn,
        ctx.share.id,
        photo_id,
        session.author_name(),
        color,
    )
    .await?;
    db::record_audit(&mut conn, None, "color_tag.set", Some(photo_id)).await?;
    publish_feedback(&state, &mut conn, &ctx).await;
    let response = contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "color": row.color, "revision": row.revision }),
        StatusCode::OK,
    );
    Ok(with_guest_cookie(response, &ctx, session.issued_secret()))
}

/// Contribution forms for the detail page, gated by the share's tier. The
/// forms ask for the guest's display name; the server re-validates
/// everything and enforces the tier on every request (design §6).
fn contribution_forms(ctx: &GalleryShare, photo_id: Uuid) -> MaudHtml {
    let token = &ctx.token;
    let tier = ctx.share.tier.as_str();
    if tier == "read" {
        return html! { p.muted { "This share is read-only." } };
    }
    html! {
        @if tier == "comment" || tier == "comment+rate" {
            form.contribution method="post" action=(format!("/s/{token}/photos/{photo_id}/comments")) {
                h3 { "Add a comment" }
                label for="comment-name" { "Your name" }
                input id="comment-name" name="author_name" type="text" maxlength="80" required;
                label for="comment-body" { "Comment" }
                // NB: maud renders a trailing `;` as a void element (no
                // closing tag) — `textarea` is not void in HTML, so the box
                // must use an explicit (empty) block or the browser swallows
                // the submit button as text inside the textarea.
                textarea id="comment-body" name="body" maxlength="2000" required {}
                button type="submit" { "Post comment" }
            }
        }
        @if tier == "comment+rate" {
            form.contribution method="post" action=(format!("/s/{token}/photos/{photo_id}/ratings")) {
                h3 { "Rate this photo" }
                label for="rating-name" { "Your name" }
                input id="rating-name" name="author_name" type="text" maxlength="80" required;
                label for="rating-value" { "Rating (1-5)" }
                input id="rating-value" name="value" type="number" min="1" max="5" required;
                button type="submit" { "Submit rating" }
            }
            form.contribution method="post" action=(format!("/s/{token}/photos/{photo_id}/color-tags")) {
                h3 { "Color tag" }
                label for="tag-name" { "Your name" }
                input id="tag-name" name="author_name" type="text" maxlength="80" required;
                label for="tag-color" { "Color" }
                select id="tag-color" name="color" {
                    @for color in lumenark_hub_core::COLOR_TAG_PALETTE {
                        option value=(color) { (color) }
                    }
                }
                button type="submit" { "Submit tag" }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Guest sessions & lifecycle (M3 design §3–§4).
// ---------------------------------------------------------------------------

/// Result of resolving a guest session for a contribution (M3 design §3).
enum GuestSessionResolution {
    /// Existing cookie session; contributions are attributed to this name.
    Existing(String),
    /// Newly claimed name; the response must set this cookie secret.
    Issued {
        author_name: String,
        secret: [u8; 32],
    },
}

impl GuestSessionResolution {
    fn author_name(&self) -> &str {
        match self {
            Self::Existing(name) => name,
            Self::Issued { author_name, .. } => author_name,
        }
    }

    fn issued_secret(&self) -> Option<&[u8; 32]> {
        match self {
            Self::Existing(_) => None,
            Self::Issued { secret, .. } => Some(secret),
        }
    }
}

/// Read the `lumenark_guest` cookie value from request headers.
fn guest_cookie_secret(headers: &HeaderMap) -> Option<&str> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| (name == "lumenark_guest").then_some(value))
}

/// Resolve the guest session for a contribution: verify an existing cookie
/// session (the request's author_name must match it), or claim the display
/// name and issue a new session secret (M3 design §3).
async fn resolve_guest_session(
    conn: &mut PgConnection,
    ctx: &GalleryShare,
    headers: &HeaderMap,
    author_name: &str,
) -> Result<GuestSessionResolution, ApiError> {
    if let Some(secret) = guest_cookie_secret(headers) {
        let hash = lumenark_hub_core::sha256_bytes(secret.as_bytes());
        let session = db::find_guest_session_by_secret(conn, ctx.share.id, &hash)
            .await?
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::FORBIDDEN,
                    "invalid_session",
                    "invalid guest session",
                )
            })?;
        if session.author_name != author_name {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "author_mismatch",
                "author_name does not match your guest session",
            ));
        }
        return Ok(GuestSessionResolution::Existing(session.author_name));
    }
    // No cookie: claim the name if free, otherwise reject impersonation.
    if db::find_guest_session_by_name(conn, ctx.share.id, author_name)
        .await?
        .is_some()
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "author_claimed",
            "display name already in use in this share; use your own browser \
             session or pick another name",
        ));
    }
    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    // Hash the hex encoding — the exact string the browser sends back in
    // the cookie — so issuance and resolution hash the same bytes.
    let secret_hex = lumenark_hub_core::to_hex(&secret);
    let hash = lumenark_hub_core::sha256_bytes(secret_hex.as_bytes());
    // The row expires with the share as known at issuance; enforcement
    // follows the share's current expiration (share middleware), so a PATCH
    // extension also extends existing sessions.
    db::create_guest_session(conn, ctx.share.id, author_name, &hash, ctx.share.expires_at).await?;
    Ok(GuestSessionResolution::Issued {
        author_name: author_name.to_string(),
        secret,
    })
}

/// Verify the guest session cookie and return the session's author name
/// (edit/delete endpoints require a session).
async fn require_guest_session(
    conn: &mut PgConnection,
    ctx: &GalleryShare,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    let Some(secret) = guest_cookie_secret(headers) else {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "session_required",
            "guest session cookie required",
        ));
    };
    let hash = lumenark_hub_core::sha256_bytes(secret.as_bytes());
    let session = db::find_guest_session_by_secret(conn, ctx.share.id, &hash)
        .await?
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::FORBIDDEN,
                "invalid_session",
                "invalid guest session",
            )
        })?;
    Ok(session.author_name)
}

/// The session's author name when a valid cookie is present (detail page
/// rendering of own-comment forms); None otherwise.
async fn guest_author_if_session(
    conn: &mut PgConnection,
    ctx: &GalleryShare,
    headers: &HeaderMap,
) -> Result<Option<String>, ApiError> {
    let Some(secret) = guest_cookie_secret(headers) else {
        return Ok(None);
    };
    let hash = lumenark_hub_core::sha256_bytes(secret.as_bytes());
    Ok(db::find_guest_session_by_secret(conn, ctx.share.id, &hash)
        .await?
        .map(|session| session.author_name))
}

/// Attach a newly issued guest session cookie to a response (M3 design §3).
fn with_guest_cookie(
    mut response: Response,
    ctx: &GalleryShare,
    secret: Option<&[u8; 32]>,
) -> Response {
    if let Some(secret) = secret {
        let cookie = format!(
            "lumenark_guest={}; HttpOnly; SameSite=Lax; Path=/s/{}",
            lumenark_hub_core::to_hex(secret),
            ctx.token
        );
        match header::HeaderValue::from_str(&cookie) {
            Ok(value) => {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            Err(err) => eprintln!("lumenark-hub: cookie build failed: {err}"),
        }
    }
    response
}

/// Contribution response shape (M3 design §4): form-encoded requests get a
/// 303 redirect back to the detail page (no-JS browser flow); JSON clients
/// keep JSON responses.
fn contribution_response(
    ctx: &GalleryShare,
    headers: &HeaderMap,
    photo_id: Uuid,
    json: serde_json::Value,
    status: StatusCode,
) -> Response {
    let is_form = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.starts_with("application/x-www-form-urlencoded"))
        .unwrap_or(false);
    if is_form {
        let location = format!("/s/{}/photos/{}", ctx.token, photo_id);
        return (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response();
    }
    (status, Json(json)).into_response()
}

#[derive(Deserialize)]
pub struct CommentEditRequest {
    body: String,
}

/// Guest edit of their own comment (M3 design §4): revision + 1, original
/// author and creation time preserved.
async fn edit_comment(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id, comment_id)): Path<(String, Uuid, Uuid)>,
    headers: HeaderMap,
    ContributionPayload(req): ContributionPayload<CommentEditRequest>,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment", "comment+rate"])?;
    let body = req.body.trim();
    let body_len = body.chars().count();
    if body_len == 0 || body_len > 2000 {
        return Err(ApiError::bad_request("body must be 1-2000 characters"));
    }
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let comment = db::find_comment(&mut conn, comment_id)
        .await?
        .ok_or_else(|| not_found("comment"))?;
    if comment.share_id != ctx.share.id || comment.photo_id != photo_id {
        return Err(not_found("comment"));
    }
    let author = require_guest_session(&mut conn, &ctx, &headers).await?;
    if comment.author_name != author {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you can only edit your own contributions",
        ));
    }
    if !db::update_comment_body(&mut conn, comment_id, body).await? {
        return Err(not_found("comment"));
    }
    db::record_audit(&mut conn, None, "comment.edit", Some(comment_id)).await?;
    publish_feedback(&state, &mut conn, &ctx).await;
    let revision = db::find_comment(&mut conn, comment_id)
        .await?
        .map(|c| c.revision)
        .unwrap_or(0);
    Ok(contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "id": comment_id, "revision": revision }),
        StatusCode::OK,
    ))
}

/// Guest delete of their own comment (tombstone; M3 design §4).
async fn delete_comment(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id, comment_id)): Path<(String, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment", "comment+rate"])?;
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let comment = db::find_comment(&mut conn, comment_id)
        .await?
        .ok_or_else(|| not_found("comment"))?;
    if comment.share_id != ctx.share.id || comment.photo_id != photo_id {
        return Err(not_found("comment"));
    }
    let author = require_guest_session(&mut conn, &ctx, &headers).await?;
    if comment.author_name != author {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you can only delete your own contributions",
        ));
    }
    db::set_comment_tombstone(&mut conn, comment_id, true).await?;
    db::record_audit(&mut conn, None, "comment.delete", Some(comment_id)).await?;
    Ok(contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "id": comment_id, "deleted": true }),
        StatusCode::OK,
    ))
}

/// Guest delete of their own rating (hidden flag; M3 design §4).
async fn delete_rating(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id, rating_id)): Path<(String, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment+rate"])?;
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let rating = db::find_rating(&mut conn, rating_id)
        .await?
        .ok_or_else(|| not_found("rating"))?;
    if rating.share_id != ctx.share.id || rating.photo_id != photo_id {
        return Err(not_found("rating"));
    }
    let author = require_guest_session(&mut conn, &ctx, &headers).await?;
    if rating.author_name != author {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you can only delete your own contributions",
        ));
    }
    db::set_rating_hidden(&mut conn, rating_id, true).await?;
    db::record_audit(&mut conn, None, "rating.delete", Some(rating_id)).await?;
    Ok(contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "id": rating_id, "deleted": true }),
        StatusCode::OK,
    ))
}

/// Guest delete of their own color tag (hidden flag; M3 design §4).
async fn delete_color_tag(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, photo_id, tag_id)): Path<(String, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_tier(&ctx, &["comment+rate"])?;
    let mut conn = state.pool.acquire().await?;
    ensure_photo_in_share(&mut conn, &ctx, photo_id).await?;
    let tag = db::find_color_tag(&mut conn, tag_id)
        .await?
        .ok_or_else(|| not_found("color tag"))?;
    if tag.share_id != ctx.share.id || tag.photo_id != photo_id {
        return Err(not_found("color tag"));
    }
    let author = require_guest_session(&mut conn, &ctx, &headers).await?;
    if tag.author_name != author {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you can only delete your own contributions",
        ));
    }
    db::set_color_tag_hidden(&mut conn, tag_id, true).await?;
    db::record_audit(&mut conn, None, "color_tag.delete", Some(tag_id)).await?;
    Ok(contribution_response(
        &ctx,
        &headers,
        photo_id,
        serde_json::json!({ "id": tag_id, "deleted": true }),
        StatusCode::OK,
    ))
}
