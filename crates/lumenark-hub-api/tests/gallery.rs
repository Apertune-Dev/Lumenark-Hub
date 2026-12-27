//! End-to-end HTTP tests for the public gallery (M2 design §4–§5): share
//! resolution, grid/detail rendering, rendition serving, metadata
//! visibility, pagination.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn gallery_serves_grid_detail_and_rendition(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "Trips").await;
    let photo = create_photo(&mut client, collection, "Sunset").await;
    let response = upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let (_share_id, token) = create_share(&mut client, collection, "read").await;

    // Grid lists the photo with a link to its detail view.
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert!(
        html.contains("Sunset"),
        "grid should contain the photo title"
    );
    assert!(html.contains(&format!("/s/{token}/photos/{photo}")));
    assert!(html.contains("loading=\"lazy\""));

    // Detail shows metadata and the (empty) comment thread.
    let request = Request::get(format!("/s/{token}/photos/{photo}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert!(html.contains("Sunset"));
    assert!(html.contains("No comments yet."));

    // Rendition serving with cache headers and ETag.
    let request = Request::get(format!("/s/{token}/renditions/{photo}.webp"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/webp"
    );
    let cache = response
        .headers()
        .get(header::CACHE_CONTROL)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cache.contains("immutable"));
    let etag = response
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), fake_webp().as_slice());

    // Conditional request returns 304.
    let request = Request::get(format!("/s/{token}/renditions/{photo}.webp"))
        .header(header::IF_NONE_MATCH, &etag)
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn unknown_revoked_and_expired_shares_are_denied(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (share_id, token) = create_share(&mut client, collection, "read").await;

    // Unknown token -> 404.
    let request = Request::get("/s/DOESNOTEXIST").body(Body::empty()).unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);

    // Revoked -> 404 (no existence leak).
    let response = client
        .signed("DELETE", &format!("/api/v1/shares/{share_id}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);

    // Expired -> 410 (expiration moved into the past directly in the DB).
    let (share_id2, token2) = create_share(&mut client, collection, "read").await;
    sqlx::query("UPDATE shares SET expires_at = now() - interval '1 hour' WHERE id = $1")
        .bind(share_id2)
        .execute(&pool)
        .await
        .unwrap();
    let request = Request::get(format!("/s/{token2}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::GONE);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn cross_collection_photos_are_not_served(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection_a = create_collection(&mut client, "A").await;
    let collection_b = create_collection(&mut client, "B").await;
    let photo_b = create_photo(&mut client, collection_b, "Secret").await;
    upload_rendition(&mut client, photo_b, "webp", &fake_webp()).await;
    let (_share, token) = create_share(&mut client, collection_a, "read").await;

    // Photo from collection B through collection A's share -> 404.
    let request = Request::get(format!("/s/{token}/photos/{photo_b}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);
    let request = Request::get(format!("/s/{token}/renditions/{photo_b}.webp"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn metadata_visibility_filters_gps_by_default(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "C").await;
    let body = r#"{"title":"P","metadata":{"iso":100,"gps_latitude":52.5,"copyright":"me"}}"#;
    let response = client
        .signed(
            "POST",
            &format!("/api/v1/collections/{collection}/photos"),
            body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let photo = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;

    // Share lists iso, gps_latitude and copyright as visible fields, but
    // allow_location stays false (the default).
    let expires = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let body = format!(
        r#"{{"collection_id":"{collection}","tier":"read","expires_at":"{expires}","metadata_visibility":{{"fields":["iso","gps_latitude","copyright"]}}}}"#
    );
    let response = client.signed("POST", "/api/v1/shares", &body).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let token = json["url"]
        .as_str()
        .unwrap()
        .strip_prefix("/s/")
        .unwrap()
        .to_string();

    let request = Request::get(format!("/s/{token}/photos/{photo}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert!(html.contains("iso"), "listed field should be visible");
    assert!(html.contains("copyright"), "listed field should be visible");
    assert!(
        !html.contains("gps_latitude"),
        "GPS must be stripped by default"
    );
    assert!(!html.contains("52.5"), "GPS value must not leak");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn grid_paginates(pool: PgPool) {
    let (mut client, _code) = TestClient::with_page_size(pool, 2).await;
    let collection = create_collection(&mut client, "C").await;
    for i in 0..3 {
        let photo = create_photo(&mut client, collection, &format!("P{i}")).await;
        upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    }
    let (_share, token) = create_share(&mut client, collection, "read").await;

    // Page 1 has 2 photos and a link to page 2.
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert_eq!(html.matches("<li>").count(), 2);
    assert!(html.contains("page=2"));

    // Page 2 has the remaining photo.
    let request = Request::get(format!("/s/{token}?page=2"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert_eq!(html.matches("<li>").count(), 1);
}
