//! Bearer API key authentication, rate limiting, and TLS peer enforcement
//! middleware (M1 design §8; M3.5/ADR-012 design §6; M6 slice 2/OQ-14).

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use governor::clock::Clock;
use lumenark_hub_identity as identity;
use std::net::SocketAddr;
use std::time::Duration;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

/// Extract the bearer credential from the `Authorization` header.
/// The scheme is matched case-insensitively (RFC 7235); exactly one
/// credential is expected.
fn bearer_key(headers: &HeaderMap) -> Result<&str, ApiError> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::unauthorized("missing Authorization header"))?;
    let (scheme, credential) = value
        .split_once(' ')
        .ok_or_else(|| ApiError::unauthorized("malformed Authorization header"))?;
    if !scheme.eq_ignore_ascii_case("bearer") || credential.is_empty() {
        return Err(ApiError::unauthorized("malformed Authorization header"));
    }
    Ok(credential)
}

/// Build the 429 response with a `Retry-After` header in whole seconds,
/// rounded up so a client that waits the indicated time is never early
/// (desktop-client-support design §H2).
fn rate_limited_response(wait: Duration) -> Response {
    let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    let mut response = ApiError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "too many requests",
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, header::HeaderValue::from(secs));
    response
}

/// Per-IP rate limiting for the public route group (design §8). The client
/// address is read from request extensions (present when served over TCP);
/// requests without it — in-process tests — share one bucket.
pub async fn rate_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let key = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    match state.limiter.check_key(&key) {
        Ok(_) => next.run(request).await,
        Err(not_until) => {
            let wait = not_until.wait_time_from(state.limiter.clock().now());
            rate_limited_response(wait)
        }
    }
}

/// Combined authentication and rate limiting for the authenticated route
/// group (desktop-client-support design §H2). Requests with a valid bearer
/// key are limited per key (`key_limiter`, `HUB_KEY_RATE_LIMIT_PER_MIN`);
/// requests without a valid key — missing, malformed, invalid, or revoked —
/// are limited per peer IP on the same bucket the public group uses, then
/// receive the normal authentication error. The buckets are separate, so
/// failures from an address never block valid keys from that address, and
/// `X-Forwarded-For` stays ignored (peer address only). Every 429 carries
/// `Retry-After` in seconds.
pub async fn auth_and_rate_limit(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    // Extract the credential before any await: &Request is not Send
    // (axum's Body is not Sync), so no request borrow may cross an await.
    let auth_result = match bearer_key(request.headers()) {
        Ok(key) => {
            let key = key.to_string();
            authenticate(&state, &key).await
        }
        Err(err) => Err(err),
    };
    match auth_result {
        Ok(key_id) => match state.key_limiter.check_key(&key_id.to_string()) {
            Ok(_) => {
                request.extensions_mut().insert(key_id);
                next.run(request).await
            }
            Err(not_until) => {
                let wait = not_until.wait_time_from(state.key_limiter.clock().now());
                rate_limited_response(wait)
            }
        },
        Err(auth_err) => match state.limiter.check_key(&ip) {
            Ok(_) => auth_err.into_response(),
            Err(not_until) => {
                let wait = not_until.wait_time_from(state.limiter.clock().now());
                rate_limited_response(wait)
            }
        },
    }
}

/// Authenticate a request per design §4 and store the key id in the request
/// extensions for handlers.
pub async fn auth_middleware(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    // Extract the credential before any await: &Request is not Send
    // (axum's Body is not Sync), so no request borrow may cross an await.
    let api_key = match bearer_key(request.headers()) {
        Ok(key) => key.to_string(),
        Err(err) => return err.into_response(),
    };
    match authenticate(&state, &api_key).await {
        Ok(key_id) => {
            request.extensions_mut().insert(key_id);
            next.run(request).await
        }
        Err(err) => err.into_response(),
    }
}

async fn authenticate(state: &AppState, api_key: &str) -> Result<Uuid, ApiError> {
    let mut conn = state.pool.acquire().await?;
    let key = identity::authenticate(&mut conn, api_key)
        .await
        .map_err(|_| ApiError::unauthorized("invalid or revoked API key"))?;
    Ok(key.id)
}

/// TLS peer enforcement (M6 slice 2, OQ-14, design §2). When
/// `AppState.require_tls` is on, a request whose peer address is present
/// and NOT loopback is refused with 426 `tls_required` — plain HTTP is
/// only accepted from localhost, so operators terminate TLS at a
/// same-host reverse proxy (Caddy/nginx) whose upstream connections
/// arrive from loopback. Requests without peer info (in-process tests)
/// and loopback peers pass; `HUB_REQUIRE_TLS=0` disables the check.
pub async fn require_tls(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !state.require_tls {
        return next.run(request).await;
    }
    let non_loopback_peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| !addr.ip().is_loopback())
        .unwrap_or(false);
    if non_loopback_peer {
        return ApiError::new(
            StatusCode::UPGRADE_REQUIRED,
            "tls_required",
            "TLS required for non-localhost connections; terminate TLS at a same-host \
             reverse proxy or bind to localhost",
        )
        .into_response();
    }
    next.run(request).await
}
