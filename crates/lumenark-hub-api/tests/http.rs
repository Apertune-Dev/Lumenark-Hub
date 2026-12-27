//! End-to-end HTTP tests: real router, real PostgreSQL, real ed25519
//! signatures through the auth middleware (M1 design §2, §4).
//! Test helpers panic on failure by design; production code bans unwrap
//! (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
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
async fn unsigned_requests_are_rejected(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    let request = Request::get("/api/v1/keys").body(Body::empty()).unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn enroll_pair_list_flow_over_http(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;

    let response = client.signed("GET", "/api/v1/keys", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json.as_array().unwrap().len(), 1);

    let (_other, _key_id) = pair_second_key(&mut client).await;

    let response = client.signed("GET", "/api/v1/keys", "").await;
    let json = body_json(response).await;
    assert_eq!(json.as_array().unwrap().len(), 2);

    let response = client.signed("GET", "/api/v1/audit", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json.as_array().unwrap().len() >= 3);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn replayed_nonce_is_rejected(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    let nonce = "fixed-nonce-1";
    let timestamp = chrono::Utc::now().timestamp().to_string();
    let first = client.build_signed("GET", "/api/v1/keys", "", nonce, &timestamp);
    let second = client.build_signed("GET", "/api/v1/keys", "", nonce, &timestamp);
    assert_eq!(client.send(first).await.status(), StatusCode::OK);
    assert_eq!(client.send(second).await.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn tampered_body_is_rejected(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    client.nonce_counter += 1;
    let nonce = format!("tamper-{}", client.nonce_counter);
    let timestamp = chrono::Utc::now().timestamp().to_string();
    // Sign one body, send another.
    let request = client.build_signed("POST", "/api/v1/pairing-codes", "{}", &nonce, &timestamp);
    let (parts, _body) = request.into_parts();
    let tampered = Request::from_parts(parts, Body::from(r#"{"unexpected":true}"#));
    let response = client.send(tampered).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn revoked_key_cannot_act(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let (other_signing, other_key_id) = pair_second_key(&mut client).await;

    let response = client
        .signed("DELETE", &format!("/api/v1/keys/{other_key_id}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // The revoked key's signatures are cryptographically valid but rejected.
    let mut other_client = TestClient {
        app: client.app.clone(),
        signing: other_signing,
        key_id: Uuid::parse_str(&other_key_id).unwrap(),
        nonce_counter: 0,
    };
    let response = other_client.signed("GET", "/api/v1/keys", "").await;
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
