//! M6 slice 2 (OQ-14, OQ-17; design §2–§3): TLS peer enforcement
//! middleware matrix and the public version endpoint.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use common::*;
use sqlx::PgPool;
use std::net::SocketAddr;

/// GET /api/v1/health with a fabricated peer address in the request
/// extensions (what `into_make_service_with_connect_info` provides when
/// served over TCP).
async fn health_from(client: &TestClient, peer: Option<SocketAddr>) -> axum::response::Response {
    let mut request = Request::get("/api/v1/health").body(Body::empty()).unwrap();
    if let Some(addr) = peer {
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    client.send(request).await
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn non_loopback_peer_is_refused_with_426(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    // Documentation-range public IP: a direct remote plain-HTTP peer.
    let peer: SocketAddr = "203.0.113.7:49152".parse().unwrap();
    let response = health_from(&client, Some(peer)).await;
    assert_eq!(response.status(), StatusCode::UPGRADE_REQUIRED);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "tls_required");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn loopback_peers_pass(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    // IPv4 and IPv6 loopback (a same-host reverse proxy's upstream).
    for peer in ["127.0.0.1:8080", "[::1]:8080"] {
        let addr: SocketAddr = peer.parse().unwrap();
        let response = health_from(&client, Some(addr)).await;
        assert_eq!(response.status(), StatusCode::OK, "peer {peer} must pass");
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn requests_without_peer_info_pass(pool: PgPool) {
    // In-process tests (and any embedding without ConnectInfo) have no
    // peer address; they must not be refused.
    let (client, _code) = TestClient::new(pool).await;
    let response = health_from(&client, None).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn disabled_flag_lets_non_loopback_peers_pass(pool: PgPool) {
    let (client, _code) = TestClient::with_require_tls(pool, false).await;
    let peer: SocketAddr = "203.0.113.7:49152".parse().unwrap();
    let response = health_from(&client, Some(peer)).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn version_endpoint_reports_api_and_hub_versions(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    // Public: no Authorization header.
    let request = Request::get("/api/v1/version").body(Body::empty()).unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["api_version"].as_str().unwrap(), "1");
    assert_eq!(
        json["hub_version"].as_str().unwrap(),
        env!("CARGO_PKG_VERSION")
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn version_endpoint_is_rate_limited(pool: PgPool) {
    // The public group's rate limit covers /version like /health.
    let (client, _code) = TestClient::with_rate_limit(pool, 2).await;
    let mut statuses = Vec::new();
    for _ in 0..5 {
        let request = Request::get("/api/v1/version").body(Body::empty()).unwrap();
        statuses.push(client.send(request).await.status());
    }
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "expected a 429 among {statuses:?}"
    );
}
