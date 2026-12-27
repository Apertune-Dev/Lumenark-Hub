//! Shared helpers for end-to-end HTTP tests: real router, real PostgreSQL,
//! real ed25519 signatures through the auth middleware.
//! Test helpers panic on failure by design; production code bans unwrap
//! (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
// Each test crate compiles this module separately and uses a different
// subset of the helpers, so unused-function warnings are expected.
#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signer, SigningKey};
use lumenark_hub_api::{AppState, router};
use lumenark_hub_core::{Algorithm, canonical_string, to_hex};
use lumenark_hub_storage::{BoxFuture, RenditionStore, StorageError};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

/// In-memory [`RenditionStore`] for tests (ADR-010 trait substitution).
#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<std::collections::HashMap<String, Vec<u8>>>,
}

impl RenditionStore for MemoryStore {
    fn put<'a>(&'a self, key: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            self.map
                .lock()
                .unwrap()
                .insert(key.to_string(), bytes.to_vec());
            Ok(())
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move { Ok(self.map.lock().unwrap().get(key).cloned()) })
    }

    fn exists<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<bool, StorageError>> {
        Box::pin(async move { Ok(self.map.lock().unwrap().contains_key(key)) })
    }
}

pub struct TestClient {
    pub app: axum::Router,
    pub signing: SigningKey,
    pub key_id: Uuid,
    pub nonce_counter: u64,
}

impl TestClient {
    /// Enroll a fresh owner over HTTP; returns the client and the one-time
    /// recovery code.
    pub async fn new(pool: PgPool) -> (Self, String) {
        Self::with_rate_limit(pool, 1000).await
    }

    pub async fn with_rate_limit(pool: PgPool, rate_limit_per_minute: u32) -> (Self, String) {
        Self::with_limits(pool, rate_limit_per_minute, 10 * 1024 * 1024).await
    }

    pub async fn with_limits(
        pool: PgPool,
        rate_limit_per_minute: u32,
        max_rendition_bytes: usize,
    ) -> (Self, String) {
        let state = AppState::new(
            pool,
            rate_limit_per_minute,
            Arc::new(MemoryStore::default()),
            max_rendition_bytes,
        );
        Self::enroll_with(state).await
    }

    /// Build a client with a custom gallery page size.
    pub async fn with_page_size(pool: PgPool, page_size: usize) -> (Self, String) {
        let state = AppState::new(
            pool,
            1000,
            Arc::new(MemoryStore::default()),
            10 * 1024 * 1024,
        )
        .with_gallery_page_size(page_size);
        Self::enroll_with(state).await
    }

    /// Build a client with a custom contribution rate limit.
    pub async fn with_contribution_limit(pool: PgPool, per_minute: u32) -> (Self, String) {
        let state = AppState::new(
            pool,
            1000,
            Arc::new(MemoryStore::default()),
            10 * 1024 * 1024,
        )
        .with_contribution_limit(per_minute);
        Self::enroll_with(state).await
    }

    async fn enroll_with(state: AppState) -> (Self, String) {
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

    /// Build a signed request per design §4. `path` is used both as the
    /// request URI and as the canonical path (no query string).
    pub fn build_signed(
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

    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.app.clone().oneshot(request).await.unwrap()
    }

    /// Send a signed request with a fresh nonce and the current timestamp.
    pub async fn signed(&mut self, method: &str, path: &str, body: &str) -> Response<Body> {
        self.nonce_counter += 1;
        let nonce = format!("nonce-{}-{}", self.key_id, self.nonce_counter);
        let timestamp = chrono::Utc::now().timestamp().to_string();
        let request = self.build_signed(method, path, body, &nonce, &timestamp);
        self.send(request).await
    }

    /// Send a signed request with a raw body and a URI whose query string is
    /// excluded from the signature (the canonical path is `Uri::path()`).
    pub async fn signed_raw(
        &mut self,
        method: &str,
        uri: &str,
        sign_path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Response<Body> {
        self.nonce_counter += 1;
        let nonce = format!("nonce-{}-{}", self.key_id, self.nonce_counter);
        let timestamp = chrono::Utc::now().timestamp().to_string();
        let canonical = canonical_string(
            Algorithm::Ed25519V1,
            method,
            sign_path,
            &timestamp,
            &nonce,
            &body,
        );
        let signature = self.signing.sign(canonical.as_bytes());
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", content_type)
            .header("x-lumenark-key-id", self.key_id.to_string())
            .header("x-lumenark-timestamp", &timestamp)
            .header("x-lumenark-nonce", &nonce)
            .header("x-lumenark-alg", "ed25519-v1")
            .header("x-lumenark-signature", BASE64.encode(signature.to_bytes()))
            .body(Body::from(body))
            .unwrap();
        self.send(request).await
    }
}

pub async fn body_json(response: Response<Body>) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

pub async fn body_text(response: Response<Body>) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Pair a second key over HTTP; returns (signing key, key id).
pub async fn pair_second_key(client: &mut TestClient) -> (SigningKey, String) {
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

/// Create a collection over the signed API; returns its id.
pub async fn create_collection(client: &mut TestClient, name: &str) -> Uuid {
    let body = format!(r#"{{"name":"{name}"}}"#);
    let response = client.signed("POST", "/api/v1/collections", &body).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    Uuid::parse_str(json["id"].as_str().unwrap()).unwrap()
}

/// Add a photo to a collection; returns its id.
pub async fn create_photo(client: &mut TestClient, collection_id: Uuid, title: &str) -> Uuid {
    let body = format!(r#"{{"title":"{title}","caption":"a caption","metadata":{{"iso":100}}}}"#);
    let response = client
        .signed(
            "POST",
            &format!("/api/v1/collections/{collection_id}/photos"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    Uuid::parse_str(json["id"].as_str().unwrap()).unwrap()
}

/// Minimal WebP-shaped bytes (RIFF....WEBP magic) for upload tests.
pub fn fake_webp() -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes.extend_from_slice(b"WEBP");
    bytes.extend_from_slice(b"fake-webp-payload");
    bytes
}

/// Upload a rendition over the signed API (query string excluded from the
/// signature); returns the response.
pub async fn upload_rendition(
    client: &mut TestClient,
    photo_id: Uuid,
    format: &str,
    bytes: &[u8],
) -> Response<Body> {
    let uri = format!("/api/v1/photos/{photo_id}/rendition?format={format}&width=2048&height=1365");
    let sign_path = format!("/api/v1/photos/{photo_id}/rendition");
    client
        .signed_raw(
            "PUT",
            &uri,
            &sign_path,
            "application/octet-stream",
            bytes.to_vec(),
        )
        .await
}

/// Create a share over the signed API; returns (share id, link token).
pub async fn create_share(
    client: &mut TestClient,
    collection_id: Uuid,
    tier: &str,
) -> (Uuid, String) {
    let expires = (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339();
    let body = format!(
        r#"{{"collection_id":"{collection_id}","tier":"{tier}","expires_at":"{expires}"}}"#
    );
    let response = client.signed("POST", "/api/v1/shares", &body).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let id = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();
    let url = json["url"].as_str().unwrap().to_string();
    let token = url.strip_prefix("/s/").unwrap().to_string();
    (id, token)
}

/// POST a contribution payload as JSON (API client style).
pub async fn post_json(client: &TestClient, path: &str, body: &str) -> Response<Body> {
    let request = Request::post(path)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    client.send(request).await
}

/// POST a contribution payload as a browser form (urlencoded, no JS).
pub async fn post_form(client: &TestClient, path: &str, body: &str) -> Response<Body> {
    let request = Request::post(path)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(Body::from(body.to_string()))
        .unwrap();
    client.send(request).await
}

/// Extract the `lumenark_guest` cookie value from a response's Set-Cookie
/// header (guest session issuance, M3 design §3).
pub fn guest_cookie(response: &Response<Body>) -> Option<String> {
    response
        .headers()
        .get(axum::http::header::SET_COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .strip_prefix("lumenark_guest=")
        .map(str::to_string)
}

/// POST a contribution payload as JSON with an optional guest session cookie.
pub async fn post_json_cookie(
    client: &TestClient,
    path: &str,
    body: &str,
    cookie: Option<&str>,
) -> Response<Body> {
    let mut builder =
        Request::post(path).header(axum::http::header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(
            axum::http::header::COOKIE,
            format!("lumenark_guest={cookie}"),
        );
    }
    let request = builder.body(Body::from(body.to_string())).unwrap();
    client.send(request).await
}

/// POST a contribution payload as a browser form with an optional guest
/// session cookie.
pub async fn post_form_cookie(
    client: &TestClient,
    path: &str,
    body: &str,
    cookie: Option<&str>,
) -> Response<Body> {
    let mut builder = Request::post(path).header(
        axum::http::header::CONTENT_TYPE,
        "application/x-www-form-urlencoded",
    );
    if let Some(cookie) = cookie {
        builder = builder.header(
            axum::http::header::COOKIE,
            format!("lumenark_guest={cookie}"),
        );
    }
    let request = builder.body(Body::from(body.to_string())).unwrap();
    client.send(request).await
}

/// GET a gallery page with an optional guest session cookie.
pub async fn get_cookie(client: &TestClient, path: &str, cookie: Option<&str>) -> Response<Body> {
    let mut builder = Request::get(path);
    if let Some(cookie) = cookie {
        builder = builder.header(
            axum::http::header::COOKIE,
            format!("lumenark_guest={cookie}"),
        );
    }
    let request = builder.body(Body::empty()).unwrap();
    client.send(request).await
}

/// Build a client for a second, unrelated user (inserted directly via SQL —
/// enroll is first-owner-only). For foreign-ownership 404 tests: foreign and
/// missing resources must be indistinguishable.
pub async fn foreign_client(client: &TestClient, pool: &PgPool) -> TestClient {
    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    let signing = SigningKey::from_bytes(&secret);
    let public_key = signing.verifying_key().to_bytes();
    let user_id: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
        .fetch_one(pool)
        .await
        .unwrap();
    let key_id: Uuid = sqlx::query_scalar(
        "INSERT INTO device_keys (user_id, public_key, label)
         VALUES ($1, $2, 'foreign') RETURNING id",
    )
    .bind(user_id)
    .bind(public_key.as_slice())
    .fetch_one(pool)
    .await
    .unwrap();
    TestClient {
        app: client.app.clone(),
        signing,
        key_id,
        nonce_counter: 0,
    }
}
