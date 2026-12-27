//! End-to-end HTTP tests for desktop-client-support slice 1 (design §H2,
//! §H4): per-key rate limiting with per-IP limiting for requests without a
//! valid key, `Retry-After` on every 429, the `/events` exemption, and the
//! configurable push body limit with its JSON `413 too_large` error.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

/// Send a GET with a well-formed but unregistered bearer key.
async fn get_with_invalid_key(client: &TestClient, path: &str) -> axum::response::Response {
    let request = Request::builder()
        .method("GET")
        .uri(path)
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", generate_api_key()),
        )
        .body(Body::empty())
        .unwrap();
    client.send(request).await
}

/// Assert the 429 carries a `Retry-After` header in whole seconds.
fn assert_retry_after(response: &axum::response::Response) {
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let value = response
        .headers()
        .get(header::RETRY_AFTER)
        .expect("429 must carry Retry-After")
        .to_str()
        .unwrap();
    let secs: u64 = value.parse().expect("Retry-After must be whole seconds");
    assert!(
        secs >= 1,
        "Retry-After must be at least 1 second, got {secs}"
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn valid_key_requests_use_the_key_bucket(pool: PgPool) {
    // IP limit 10 (the production default), key limit 600 (default).
    let (client, _code) = TestClient::with_rate_limits(pool, 10, 600, 32 * 1024 * 1024).await;
    // Enrollment consumed one IP token; 100 quick authenticated requests
    // must all pass on the key bucket — and must not touch the IP bucket
    // (only 9 IP tokens remain, so any IP accounting would 429).
    for i in 0..100 {
        let response = client.authed("GET", "/api/v1/keys", "").await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "request {i} with a valid key must pass"
        );
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn failed_auth_is_limited_per_ip_and_does_not_block_valid_keys(pool: PgPool) {
    // IP limit 5, key limit 1000. Enrollment consumes one IP token.
    let (client, _code) = TestClient::with_rate_limits(pool, 5, 1000, 32 * 1024 * 1024).await;
    // Four failed authentications pass through to the normal 401.
    for i in 0..4 {
        let response = get_with_invalid_key(&client, "/api/v1/keys").await;
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "failed auth {i} within the IP limit must be a 401"
        );
    }
    // The fifth exhausts the IP bucket: 429 with Retry-After.
    let response = get_with_invalid_key(&client, "/api/v1/keys").await;
    assert_retry_after(&response);
    // The IP bucket being exhausted must not block the valid key.
    for i in 0..10 {
        let response = client.authed("GET", "/api/v1/keys", "").await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "valid key request {i} must pass despite the exhausted IP bucket"
        );
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn key_bucket_exhaustion_returns_429_with_retry_after(pool: PgPool) {
    // Key limit 2: two authenticated requests pass, the third is limited.
    let (client, _code) = TestClient::with_rate_limits(pool, 1000, 2, 32 * 1024 * 1024).await;
    for _ in 0..2 {
        let response = client.authed("GET", "/api/v1/keys", "").await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    let response = client.authed("GET", "/api/v1/keys", "").await;
    assert_retry_after(&response);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "rate_limited");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn public_group_429_carries_retry_after(pool: PgPool) {
    // IP limit 2: enrollment takes one token, one /health passes, the
    // next is limited — on the public group's own limiter.
    let (client, _code) = TestClient::with_rate_limits(pool, 2, 1000, 32 * 1024 * 1024).await;
    let request = Request::get("/api/v1/health").body(Body::empty()).unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let request = Request::get("/api/v1/health").body(Body::empty()).unwrap();
    let response = client.send(request).await;
    assert_retry_after(&response);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn events_stream_is_exempt_from_rate_limits(pool: PgPool) {
    // Key limit 1: the first authenticated request passes, the second is
    // limited — but /events only authenticates, it is not rate-limited.
    let (client, _code) = TestClient::with_rate_limits(pool, 1000, 1, 32 * 1024 * 1024).await;
    let response = client.authed("GET", "/api/v1/keys", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = client.authed("GET", "/api/v1/keys", "").await;
    assert_retry_after(&response);
    let request = client.authed_request("GET", "/api/v1/events", "");
    let response = client.send(request).await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "/events must stay exempt from the request rate limit"
    );
}

/// Build a push body whose single change payload pads to roughly
/// `payload_bytes` bytes.
fn push_body_with_payload(payload_bytes: usize) -> String {
    let change = serde_json::json!({
        "id": Uuid::new_v4(),
        "record_id": Uuid::new_v4(),
        "record_type": "metadata_field",
        "field": "caption",
        "revision": 1,
        "client_timestamp": "2026-12-27T10:00:00Z",
        "payload": {"value": "x".repeat(payload_bytes)}
    });
    serde_json::json!({"base_cursor": 0, "changes": [change]}).to_string()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn push_within_the_default_limit_passes(pool: PgPool) {
    // Default cap: 32 MiB. A ~20 MiB push must be accepted.
    let (client, _code) = TestClient::new(pool).await;
    let project = create_project(&client, "P").await;
    let body = push_body_with_payload(20 * 1024 * 1024);
    assert!(
        body.len() > 19 * 1024 * 1024 && body.len() < 32 * 1024 * 1024,
        "test body must be ~20 MiB, got {}",
        body.len()
    );
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn push_above_the_configured_limit_gets_json_413(pool: PgPool) {
    // Cap 4096 bytes: a small push passes, a larger one gets the JSON
    // 413 too_large error stating the limit.
    let (client, _code) = TestClient::with_rate_limits(pool, 1000, 1000, 4096).await;
    let project = create_project(&client, "P").await;

    let small = push_body_with_payload(100);
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &small,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let large = push_body_with_payload(8000);
    assert!(large.len() > 4096);
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &large,
        )
        .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "too_large");
    let message = json["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("4096"),
        "413 message must state the limit, got: {message}"
    );
}
