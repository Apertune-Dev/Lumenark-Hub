//! ed25519-v1 signed-request authentication and rate limiting middleware
//! (M1 design §4, §8).

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{Duration, Utc};
use lumenark_hub_core::{Algorithm, canonical_string};
use lumenark_hub_db as db;
use lumenark_hub_identity::verify_signature;
use std::net::SocketAddr;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

const TIMESTAMP_WINDOW_SECS: i64 = 300;
const MAX_BODY_BYTES: usize = 1024 * 1024;

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, ApiError> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::unauthorized(format!("missing header {name}")))
}

/// Per-IP rate limiting for the route groups (design §8). The client address
/// is read from request extensions (present when served over TCP); requests
/// without it — in-process tests — share one bucket.
pub async fn rate_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let key = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    match state.limiter.check_key(&key) {
        Ok(_) => next.run(request).await,
        Err(_) => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many requests",
        )
        .into_response(),
    }
}

/// Authenticate a request per design §4 and store the key id in the request
/// extensions for handlers.
pub async fn auth_middleware(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    match authenticate(&state, &mut request).await {
        Ok(key_id) => {
            request.extensions_mut().insert(key_id);
            next.run(request).await
        }
        Err(err) => err.into_response(),
    }
}

async fn authenticate(state: &AppState, request: &mut Request) -> Result<Uuid, ApiError> {
    let (key_id, timestamp, nonce, signature_b64, alg) = {
        let headers = request.headers();
        (
            Uuid::parse_str(header(headers, "x-lumenark-key-id")?)
                .map_err(|_| ApiError::unauthorized("invalid key id"))?,
            header(headers, "x-lumenark-timestamp")?.to_string(),
            header(headers, "x-lumenark-nonce")?.to_string(),
            header(headers, "x-lumenark-signature")?.to_string(),
            Algorithm::parse(header(headers, "x-lumenark-alg")?)
                .ok_or_else(|| ApiError::unauthorized("unsupported algorithm"))?,
        )
    };

    let ts: i64 = timestamp
        .parse()
        .map_err(|_| ApiError::unauthorized("invalid timestamp"))?;
    let now = Utc::now().timestamp();
    if (now - ts).abs() > TIMESTAMP_WINDOW_SECS {
        return Err(ApiError::unauthorized("timestamp outside allowed window"));
    }

    let method = request.method().as_str().to_string();
    // The canonical path is the original request path, before router nesting
    // strips the /api/v1 prefix (axum's OriginalUri extension; design §4).
    let path = request
        .extensions()
        .get::<axum::extract::OriginalUri>()
        .map(|original| original.0.path().to_string())
        .unwrap_or_else(|| request.uri().path().to_string());

    // Buffer the body for the body hash, then restore it for downstream.
    let body = std::mem::replace(request.body_mut(), Body::empty());
    let body_bytes = axum::body::to_bytes(body, MAX_BODY_BYTES)
        .await
        .map_err(|_| ApiError::bad_request("body too large or unreadable"))?;
    *request.body_mut() = Body::from(body_bytes.clone());

    let mut conn = state.pool.acquire().await?;
    let key = db::find_device_key(&mut conn, key_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("unknown key"))?;
    if key.revoked_at.is_some() {
        return Err(ApiError::unauthorized("key revoked"));
    }

    // Replay protection: the nonce must be new for this key (design §4).
    let nonce_expires = Utc::now() + Duration::seconds(TIMESTAMP_WINDOW_SECS * 2);
    if !db::record_nonce(&mut conn, key_id, &nonce, nonce_expires).await? {
        return Err(ApiError::unauthorized("replayed nonce"));
    }

    let message = canonical_string(alg, &method, &path, &timestamp, &nonce, &body_bytes);
    let signature = BASE64
        .decode(&signature_b64)
        .map_err(|_| ApiError::unauthorized("invalid signature encoding"))?;
    if !verify_signature(&key.public_key, message.as_bytes(), &signature)? {
        return Err(ApiError::unauthorized("signature verification failed"));
    }
    Ok(key_id)
}
