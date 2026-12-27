//! Public web gallery (M2 design §4–§5, ADR-009): share-link resolution,
//! server-rendered grid and detail views (maud templates), and rendition
//! serving with immutable caching. Guests arrive via `/s/{token}` links;
//! no signatures — the link token is the only credential.

use axum::Router;
use axum::body::Body;
use axum::extract::{Extension, OriginalUri, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use chrono::Utc;
use lumenark_hub_db as db;
use maud::{DOCTYPE, Html as MaudHtml, html};
use serde::Deserialize;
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
    Router::new()
        .route("/{token}", get(grid))
        .route("/{token}/photos/{photo_id}", get(detail))
        .route("/{token}/renditions/{file}", get(serve_rendition))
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
) -> Result<Html<String>, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let photo = db::find_photo(&mut conn, photo_id)
        .await?
        .filter(|p| p.collection_id == ctx.share.collection_id)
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
        )
        .into_string(),
    ))
}

async fn serve_rendition(
    State(state): State<AppState>,
    Extension(ctx): Extension<GalleryShare>,
    Path((_, file)): Path<(String, String)>,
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
        .filter(|p| p.collection_id == ctx.share.collection_id)
        .ok_or_else(|| not_found("rendition"))?;
    let rendition = db::find_rendition(&mut conn, photo.id, format)
        .await?
        .ok_or_else(|| not_found("rendition"))?;

    let etag = format!("\"{}\"", rendition.sha256);
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').any(|tag| tag.trim() == etag.as_str()))
        .unwrap_or(false);
    if not_modified {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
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
        .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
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
                                img src=(format!("/s/{token}/renditions/{}.{}", photo.id, photo.format))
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
                img src=(format!("/s/{token}/renditions/{}.{}", photo.id, rendition.format))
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
                            }
                        }
                    }
                }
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
