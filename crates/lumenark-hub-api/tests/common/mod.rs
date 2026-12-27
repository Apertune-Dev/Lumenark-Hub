//! Shared helpers for end-to-end HTTP tests: real router, real PostgreSQL,
//! bearer API key authentication through the auth middleware (M3.5/ADR-012).
//! Test helpers panic on failure by design; production code bans unwrap
//! (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
// Each test crate compiles this module separately and uses a different
// subset of the helpers, so unused-function warnings are expected.
#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use lumenark_hub_api::{AppState, router};
use lumenark_hub_core::{sha256_bytes, to_hex};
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

    fn delete<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            self.map.lock().unwrap().remove(key);
            Ok(())
        })
    }
}

pub struct TestClient {
    pub app: axum::Router,
    /// The client-generated bearer API key (64 hex chars, M3.5/ADR-012).
    pub api_key: String,
    pub key_id: Uuid,
}

/// Generate a fresh client API key: 32 random bytes as 64 hex chars.
pub fn generate_api_key() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    to_hex(&bytes)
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

    /// Build a client with explicit IP rate limit, per-key rate limit, and
    /// push body cap (desktop-client-support slice 1 tests).
    pub async fn with_rate_limits(
        pool: PgPool,
        ip_per_minute: u32,
        key_per_minute: u32,
        max_push_bytes: usize,
    ) -> (Self, String) {
        let state = AppState::new(
            pool,
            ip_per_minute,
            Arc::new(MemoryStore::default()),
            10 * 1024 * 1024,
        )
        .with_key_rate_limit(key_per_minute)
        .with_max_push_bytes(max_push_bytes);
        Self::enroll_with(state).await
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

    /// Build a client whose in-memory store is shared with the caller, so
    /// tests can assert on stored relay bytes (M4 slice 4).
    pub async fn with_shared_store(pool: PgPool) -> (Self, String, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::default());
        let state = AppState::new(pool, 1000, store.clone(), 10 * 1024 * 1024);
        let (client, code) = Self::enroll_with(state).await;
        (client, code, store)
    }

    /// Build a client with a shared store and a small file-relay size cap
    /// (M4 slice 4 size-limit tests).
    pub async fn with_relay_limit(
        pool: PgPool,
        max_file_relay_bytes: usize,
    ) -> (Self, String, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::default());
        let state = AppState::new(pool, 1000, store.clone(), 10 * 1024 * 1024)
            .with_max_file_relay_bytes(max_file_relay_bytes);
        let (client, code) = Self::enroll_with(state).await;
        (client, code, store)
    }

    /// Build a client with TLS peer enforcement on/off (M6 slice 2
    /// middleware matrix tests).
    pub async fn with_require_tls(pool: PgPool, require_tls: bool) -> (Self, String) {
        let state = AppState::new(
            pool,
            1000,
            Arc::new(MemoryStore::default()),
            10 * 1024 * 1024,
        )
        .with_require_tls(require_tls);
        Self::enroll_with(state).await
    }

    /// Build a client from a caller-provided AppState (used by the
    /// stream-connections slice 2 pool-exhaustion test, which needs a pool with
    /// a tiny max_connections).
    pub async fn with_state(state: AppState) -> (Self, String) {
        Self::enroll_with(state).await
    }

    /// Build a client and also return a clone of its AppState, with a fast
    /// event-stream heartbeat (change-notifications tests drive the stream
    /// task directly).
    pub async fn with_app_state(pool: PgPool) -> (Self, String, AppState) {
        let state = AppState::new(
            pool,
            1000,
            Arc::new(MemoryStore::default()),
            10 * 1024 * 1024,
        )
        .with_event_heartbeat(std::time::Duration::from_millis(50));
        let state_clone = state.clone();
        let (client, code) = Self::enroll_with(state).await;
        (client, code, state_clone)
    }

    async fn enroll_with(state: AppState) -> (Self, String) {
        let app = router(state);
        let api_key = generate_api_key();

        let body = format!(r#"{{"api_key":"{api_key}","label":"test-device"}}"#);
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
                api_key,
                key_id,
            },
            recovery_code,
        )
    }

    /// Build an authenticated request: `Authorization: Bearer <api_key>`
    /// (M3.5/ADR-012). `path` is the request URI.
    pub fn authed_request(&self, method: &str, path: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.api_key))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.app.clone().oneshot(request).await.unwrap()
    }

    /// Send an authenticated JSON request.
    pub async fn authed(&self, method: &str, path: &str, body: &str) -> Response<Body> {
        let request = self.authed_request(method, path, body);
        self.send(request).await
    }

    /// Send an authenticated request with a raw body and content type
    /// (rendition uploads).
    pub async fn authed_raw(
        &self,
        method: &str,
        uri: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Response<Body> {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.api_key))
            .header(header::CONTENT_TYPE, content_type)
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
pub async fn pair_second_key(client: &TestClient) -> (String, String) {
    let response = client.authed("POST", "/api/v1/pairing-codes", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let code = json["code"].as_str().unwrap().to_string();

    let api_key = generate_api_key();
    let body = format!(r#"{{"code":"{code}","api_key":"{api_key}","label":"second"}}"#);
    let request = Request::post("/api/v1/pair")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let key_id = json["key_id"].as_str().unwrap().to_string();
    (api_key, key_id)
}

/// Create a collection over the authenticated API; returns its id.
pub async fn create_collection(client: &TestClient, name: &str) -> Uuid {
    let body = format!(r#"{{"name":"{name}"}}"#);
    let response = client.authed("POST", "/api/v1/collections", &body).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    Uuid::parse_str(json["id"].as_str().unwrap()).unwrap()
}

/// Add a photo to a collection; returns its id.
pub async fn create_photo(client: &TestClient, collection_id: Uuid, title: &str) -> Uuid {
    let body = format!(r#"{{"title":"{title}","caption":"a caption","metadata":{{"iso":100}}}}"#);
    let response = client
        .authed(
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

/// Upload a rendition over the authenticated API; returns the response.
pub async fn upload_rendition(
    client: &TestClient,
    photo_id: Uuid,
    format: &str,
    bytes: &[u8],
) -> Response<Body> {
    let uri = format!("/api/v1/photos/{photo_id}/rendition?format={format}&width=2048&height=1365");
    client
        .authed_raw("PUT", &uri, "application/octet-stream", bytes.to_vec())
        .await
}

/// Create a share over the authenticated API; returns (share id, link token).
pub async fn create_share(client: &TestClient, collection_id: Uuid, tier: &str) -> (Uuid, String) {
    let expires = (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339();
    let body = format!(
        r#"{{"collection_id":"{collection_id}","tier":"{tier}","expires_at":"{expires}"}}"#
    );
    let response = client.authed("POST", "/api/v1/shares", &body).await;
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
    let api_key = generate_api_key();
    let key_bytes = lumenark_hub_core::from_hex(&api_key).unwrap();
    let key_hash = sha256_bytes(&key_bytes);
    let user_id: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
        .fetch_one(pool)
        .await
        .unwrap();
    let key_id: Uuid = sqlx::query_scalar(
        "INSERT INTO device_keys (user_id, key_hash, label, algorithm)
         VALUES ($1, $2, 'foreign', 'bearer-v1') RETURNING id",
    )
    .bind(user_id)
    .bind(key_hash.as_slice())
    .fetch_one(pool)
    .await
    .unwrap();
    TestClient {
        app: client.app.clone(),
        api_key,
        key_id,
    }
}

/// Create a collaborative project over the authenticated API; returns its id
/// (M4 slice 2).
pub async fn create_project(client: &TestClient, name: &str) -> Uuid {
    let body = format!(r#"{{"name":"{name}"}}"#);
    let response = client.authed("POST", "/api/v1/projects", &body).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    Uuid::parse_str(json["id"].as_str().unwrap()).unwrap()
}

/// Create a project invite code over the authenticated API; returns the
/// plaintext code (M4 slice 2).
pub async fn create_invite_code(client: &TestClient, project_id: Uuid) -> String {
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project_id}/invite-codes"),
            "{}",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    json["code"].as_str().unwrap().to_string()
}

/// Redeem a project invite code; returns the raw response so tests can
/// assert on status (M4 slice 2).
pub async fn redeem_invite(client: &TestClient, code: &str) -> Response<Body> {
    let body = format!(r#"{{"code":"{code}"}}"#);
    client
        .authed("POST", "/api/v1/projects/invitations/redeem", &body)
        .await
}

/// Join a project as a new identity via the public invitation join route
/// (desktop-client-support H1), with the invite code created by the owner
/// carrying `role` (H3). Returns the joiner's client handle.
pub async fn join_with_role(
    owner: &TestClient,
    project: Uuid,
    role: &str,
    display_name: &str,
) -> TestClient {
    let body = serde_json::json!({"role": role}).to_string();
    let response = owner
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/invite-codes"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let code = body_json(response).await["code"]
        .as_str()
        .unwrap()
        .to_string();
    let api_key = generate_api_key();
    let join_body = serde_json::json!({
        "code": code,
        "api_key": api_key,
        "label": "joined",
        "display_name": display_name,
    })
    .to_string();
    let request = Request::post("/api/v1/projects/invitations/join")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(join_body))
        .unwrap();
    let response = owner.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let key_id = Uuid::parse_str(json["key_id"].as_str().unwrap()).unwrap();
    TestClient {
        app: owner.app.clone(),
        api_key,
        key_id,
    }
}
