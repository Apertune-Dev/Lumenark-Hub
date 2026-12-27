//! End-to-end HTTP tests: real router, real PostgreSQL, real ed25519
//! signatures through the auth middleware (M1 design §2, §4).
// Test helpers panic on failure by design; production code bans unwrap
// (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signer, SigningKey};
use lumenark_hub_api::{AppState, router};
use lumenark_hub_core::{Algorithm, canonical_string, to_hex};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

struct TestClient {
    app: axum::Router,
    signing: SigningKey,
    key_id: Uuid,
    nonce_counter: u64,
}

impl TestClient {
    /// Enroll a fresh owner over HTTP; returns the client and the one-time
    /// recovery code.
    async fn new(pool: PgPool) -> (Self, String) {
        Self::with_rate_limit(pool, 1000).await
    }

    async fn with_rate_limit(pool: PgPool, rate_limit_per_minute: u32) -> (Self, String) {
        let state = AppState::new(pool, rate_limit_per_minute);
        let app = router(state);
        let mut secret = [0u8; 32];
        rand::fill(&mut secret);
        let signing = SigningKey::from_bytes(&secret);
        let public_hex = to_hex(&signing.verifying_key().to_bytes());

        let body = format!(r#"{{"public_key":"{public_hex}","label":"test-device"}}"#);
        let request = Request::post("/api/v1/enroll")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let json = body_json(response).await;
        let key_id = Uuid::parse_str(json["key_id"].as_str().unwrap()).unwrap();
        let recovery_code = json["recovery_code"].as_str().unwrap().to_string();
        (
            Self {
                app,
                signing,
                key_id,
                nonce_counter: 0,
            },
            recovery_code,
        )
    }

    /// Build a signed request per design §4.
    fn build_signed(
        &self,
        method: &str,
        path: &str,
        body: &str,
        nonce: &str,
        timestamp: &str,
    ) -> Request<Body> {
        let canonical = canonical_string(
            Algorithm::Ed25519V1,
            method,
            path,
            timestamp,
            nonce,
            body.as_bytes(),
        );
        let signature = self.signing.sign(canonical.as_bytes());
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-lumenark-key-id", self.key_id.to_string())
            .header("x-lumenark-timestamp", timestamp)
            .header("x-lumenark-nonce", nonce)
            .header("x-lumenark-alg", "ed25519-v1")
            .header("x-lumenark-signature", BASE64.encode(signature.to_bytes()))
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.app.clone().oneshot(request).await.unwrap()
    }

    /// Send a signed request with a fresh nonce and the current timestamp.
    async fn signed(&mut self, method: &str, path: &str, body: &str) -> Response<Body> {
        self.nonce_counter += 1;
        let nonce = format!("nonce-{}-{}", self.key_id, self.nonce_counter);
        let timestamp = chrono::Utc::now().timestamp().to_string();
        let request = self.build_signed(method, path, body, &nonce, &timestamp);
        self.send(request).await
    }
}

async fn body_json(response: Response<Body>) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// Pair a second key over HTTP; returns (signing key, key id).
async fn pair_second_key(client: &mut TestClient) -> (SigningKey, String) {
    let response = client.signed("POST", "/api/v1/pairing-codes", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let code = json["code"].as_str().unwrap().to_string();

    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    let other = SigningKey::from_bytes(&secret);
    let other_hex = to_hex(&other.verifying_key().to_bytes());
    let body = format!(r#"{{"code":"{code}","public_key":"{other_hex}","label":"second"}}"#);
    let request = Request::post("/api/v1/pair")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let key_id = json["key_id"].as_str().unwrap().to_string();
    (other, key_id)
}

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
