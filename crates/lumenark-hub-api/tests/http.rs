//! End-to-end HTTP tests: real router, real PostgreSQL, bearer API key
//! authentication through the auth middleware (M1 design §2; M3.5/ADR-012).
//! Test helpers panic on failure by design; production code bans unwrap
//! (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn health_is_public(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    let request = Request::get("/api/v1/health").body(Body::empty()).unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn missing_credentials_are_rejected(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    let request = Request::get("/api/v1/keys").body(Body::empty()).unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn malformed_and_unknown_keys_are_rejected(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;

    // Wrong scheme.
    let request = Request::get("/api/v1/keys")
        .header(header::AUTHORIZATION, "Token abc")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        client.send(request).await.status(),
        StatusCode::UNAUTHORIZED
    );

    // Malformed key format (not 64 hex chars).
    let request = Request::get("/api/v1/keys")
        .header(header::AUTHORIZATION, "Bearer not-a-key")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        client.send(request).await.status(),
        StatusCode::UNAUTHORIZED
    );

    // Well-formed but unregistered key.
    let unknown = generate_api_key();
    let request = Request::get("/api/v1/keys")
        .header(header::AUTHORIZATION, format!("Bearer {unknown}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        client.send(request).await.status(),
        StatusCode::UNAUTHORIZED
    );

    // The scheme is case-insensitive (RFC 7235): lowercase bearer works.
    let request = Request::get("/api/v1/keys")
        .header(header::AUTHORIZATION, format!("bearer {}", client.api_key))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn enroll_pair_list_flow_over_http(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;

    let response = client.authed("GET", "/api/v1/keys", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json.as_array().unwrap().len(), 1);
    assert_eq!(json[0]["algorithm"].as_str().unwrap(), "bearer-v1");

    let (_other_key, _key_id) = pair_second_key(&client).await;

    let response = client.authed("GET", "/api/v1/keys", "").await;
    let json = body_json(response).await;
    assert_eq!(json.as_array().unwrap().len(), 2);

    let response = client.authed("GET", "/api/v1/audit", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json.as_array().unwrap().len() >= 3);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn revoked_key_cannot_act(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    let (other_api_key, other_key_id) = pair_second_key(&client).await;

    let response = client
        .authed("DELETE", &format!("/api/v1/keys/{other_key_id}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // The revoked key is well-formed but rejected.
    let other_client = TestClient {
        app: client.app.clone(),
        api_key: other_api_key,
        key_id: Uuid::parse_str(&other_key_id).unwrap(),
    };
    let response = other_client.authed("GET", "/api/v1/keys", "").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn rate_limit_returns_429(pool: PgPool) {
    let (client, _code) = TestClient::with_rate_limit(pool, 2).await;
    let mut statuses = Vec::new();
    for _ in 0..5 {
        let request = Request::get("/api/v1/health").body(Body::empty()).unwrap();
        statuses.push(client.send(request).await.status());
    }
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "expected a 429 among {statuses:?}"
    );
}
