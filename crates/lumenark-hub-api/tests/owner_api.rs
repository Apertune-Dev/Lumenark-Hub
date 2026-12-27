//! End-to-end HTTP tests for the M2 owner API (design §3–§4): collections,
//! photos, rendition upload, shares.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn owner_collection_photo_rendition_share_flow(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "Trips").await;
    let photo = create_photo(&mut client, collection, "Sunset").await;

    // Upload a WebP rendition.
    let response = upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["format"].as_str().unwrap(), "webp");
    assert_eq!(json["width"].as_i64().unwrap(), 2048);
    assert_eq!(json["sha256"].as_str().unwrap().len(), 64);

    // Create, list, revoke a share.
    let (share_id, token) = create_share(&mut client, collection, "comment").await;
    assert_eq!(token.len(), 52, "32 bytes encode to 52 Crockford chars");

    let response = client.signed("GET", "/api/v1/shares", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let shares = json.as_array().unwrap();
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0]["id"].as_str().unwrap(), share_id.to_string());
    assert_eq!(shares[0]["tier"].as_str().unwrap(), "comment");
    assert!(
        shares[0].get("token_hash").is_none(),
        "token hash must never serialize"
    );
    assert!(
        shares[0].get("url").is_none(),
        "list must not re-show share tokens"
    );

    let response = client
        .signed("DELETE", &format!("/api/v1/shares/{share_id}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    // Revoke is idempotent.
    let response = client
        .signed("DELETE", &format!("/api/v1/shares/{share_id}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // The audit trail recorded the owner actions.
    let response = client.signed("GET", "/api/v1/audit", "").await;
    let json = body_json(response).await;
    let actions: Vec<&str> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for expected in [
        "collection.create",
        "photo.create",
        "rendition.upload",
        "share.create",
        "share.revoke",
    ] {
        assert!(
            actions.contains(&expected),
            "missing audit action {expected} in {actions:?}"
        );
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn rendition_validation_rejects_bad_input(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;

    // Wrong magic bytes.
    let response = upload_rendition(&mut client, photo, "webp", b"not an image").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // Mismatched declared format.
    let response = upload_rendition(&mut client, photo, "jpeg", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // Unsupported format parameter.
    let response = upload_rendition(&mut client, photo, "png", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // Unknown photo.
    let response = upload_rendition(&mut client, Uuid::new_v4(), "webp", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn oversized_rendition_is_rejected(pool: PgPool) {
    let (mut client, _code) = TestClient::with_limits(pool, 1000, 16).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    let response = upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn unknown_resources_are_not_found(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let unknown = Uuid::new_v4();

    let response = client
        .signed(
            "POST",
            &format!("/api/v1/collections/{unknown}/photos"),
            r#"{"title":"x"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let expires = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let body = format!(r#"{{"collection_id":"{unknown}","tier":"read","expires_at":"{expires}"}}"#);
    let response = client.signed("POST", "/api/v1/shares", &body).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = client
        .signed("DELETE", &format!("/api/v1/shares/{unknown}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn share_validation_rejects_bad_input(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "C").await;
    let expires = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();

    // Invalid tier.
    let body =
        format!(r#"{{"collection_id":"{collection}","tier":"admin","expires_at":"{expires}"}}"#);
    let response = client.signed("POST", "/api/v1/shares", &body).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Expiration in the past.
    let past = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
    let body = format!(r#"{{"collection_id":"{collection}","tier":"read","expires_at":"{past}"}}"#);
    let response = client.signed("POST", "/api/v1/shares", &body).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
