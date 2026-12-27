//! M6 slice 1 (OQ-18, design §1a): rendition route body limit tests.
//! The route now carries `DefaultBodyLimit::max(max_rendition_bytes)` so
//! axum's default 2 MiB no longer rejects uploads the configured cap
//! allows; the handler's own size check remains the authoritative cap.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn rendition_over_two_mib_under_cap_is_accepted(pool: PgPool) {
    // Default cap is 10 MiB; axum's default body limit is 2 MiB. A 3 MiB
    // upload must succeed — before this fix the route fell under axum's
    // default and rejected it with 413.
    let (client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&client, "C").await;
    let photo = create_photo(&client, collection, "P").await;

    let mut body = fake_webp();
    body.resize(3 * 1024 * 1024, 0);
    let response = upload_rendition(&client, photo, "webp", &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["byte_size"].as_i64().unwrap(), 3 * 1024 * 1024);
    assert_eq!(json["format"].as_str().unwrap(), "webp");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn rendition_over_cap_is_still_rejected(pool: PgPool) {
    // Cap 1 MiB; a 3 MiB upload exceeds it and is refused with 413.
    // (The route body limit now rejects at the cap, as the M4 relay
    // route does; the handler check stays as defense in depth.)
    let (client, _code) = TestClient::with_limits(pool, 1000, 1024 * 1024).await;
    let collection = create_collection(&client, "C").await;
    let photo = create_photo(&client, collection, "P").await;

    let mut body = fake_webp();
    body.resize(3 * 1024 * 1024, 0);
    let response = upload_rendition(&client, photo, "webp", &body).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn rendition_at_cap_is_accepted(pool: PgPool) {
    // Boundary: a body exactly at the configured cap passes both the
    // route body limit and the handler check.
    let cap = 64 * 1024;
    let (client, _code) = TestClient::with_limits(pool, 1000, cap).await;
    let collection = create_collection(&client, "C").await;
    let photo = create_photo(&client, collection, "P").await;

    let mut body = fake_webp();
    body.resize(cap, 0);
    let response = upload_rendition(&client, photo, "webp", &body).await;
    assert_eq!(response.status(), StatusCode::OK);

    let mut over = fake_webp();
    over.resize(cap + 1, 0);
    let response = upload_rendition(&client, photo, "webp", &over).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
