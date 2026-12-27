//! Photo-removal-file-deletion change (PR B): removing a photo deletes its
//! rendition rows in the same transaction as the soft-delete and its stored
//! files best-effort after commit. Share revoke/expiration keeps files
//! (unchanged, covered by the existing share tests).
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use lumenark_hub_storage::RenditionStore;
use sqlx::PgPool;
use uuid::Uuid;

/// Minimal JPEG-shaped bytes (FF D8 FF magic) for upload tests.
fn fake_jpeg() -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
    bytes.extend_from_slice(b"fake-jpeg-payload");
    bytes
}

async fn rendition_row_count(pool: &PgPool, photo: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM renditions WHERE photo_id = $1")
        .bind(photo)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn photo_remove_audit_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'photo.remove'")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn removal_deletes_rendition_rows_and_files(pool: PgPool) {
    let (client, _code, store) = TestClient::with_shared_store(pool.clone()).await;
    let collection = create_collection(&client, "C").await;
    let photo_a = create_photo(&client, collection, "A").await;
    let photo_b = create_photo(&client, collection, "B").await;
    assert_eq!(
        upload_rendition(&client, photo_a, "webp", &fake_webp())
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        upload_rendition(&client, photo_b, "jpeg", &fake_jpeg())
            .await
            .status(),
        StatusCode::OK
    );
    let key_a = lumenark_hub_storage::rendition_key(collection, photo_a, "webp");
    let key_b = lumenark_hub_storage::rendition_key(collection, photo_b, "jpeg");
    assert!(store.exists(&key_a).await.unwrap());
    assert!(store.exists(&key_b).await.unwrap());
    let (_share_id, token) = create_share(&client, collection, "read").await;

    // Remove photo A.
    let response = client
        .authed("DELETE", &format!("/api/v1/photos/{photo_a}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // Rows gone in the same transaction as the soft-delete; files gone
    // best-effort after commit.
    assert_eq!(rendition_row_count(&pool, photo_a).await, 0);
    assert!(!store.exists(&key_a).await.unwrap(), "file A deleted");
    assert_eq!(photo_remove_audit_count(&pool).await, 1);

    // The removed photo is no longer served anywhere.
    let request = Request::get(format!("/s/{token}/renditions/{photo_a}.webp"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);
    let request = Request::get(format!("/s/{token}/photos/{photo_a}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);
    let html = body_text(get_cookie(&client, &format!("/s/{token}"), None).await).await;
    assert!(!html.contains("alt=\"A\""), "removed photo leaves the grid");

    // Other photos of the same collection keep their renditions and stay
    // served.
    assert_eq!(rendition_row_count(&pool, photo_b).await, 1);
    assert!(store.exists(&key_b).await.unwrap(), "file B kept");
    let request = Request::get(format!("/s/{token}/renditions/{photo_b}.jpeg"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::OK);
    let html = body_text(get_cookie(&client, &format!("/s/{token}"), None).await).await;
    assert!(html.contains("alt=\"B\""), "remaining photo still listed");

    // Idempotent: a second delete is still 204 and does not re-audit.
    let response = client
        .authed("DELETE", &format!("/api/v1/photos/{photo_a}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(photo_remove_audit_count(&pool).await, 1);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn removal_without_renditions_still_204(pool: PgPool) {
    let (client, _code) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&client, "C").await;
    let photo = create_photo(&client, collection, "P").await;

    let response = client
        .authed("DELETE", &format!("/api/v1/photos/{photo}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(rendition_row_count(&pool, photo).await, 0);
    assert_eq!(photo_remove_audit_count(&pool).await, 1);

    // Repeat delete: still 204, no re-audit.
    let response = client
        .authed("DELETE", &format!("/api/v1/photos/{photo}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(photo_remove_audit_count(&pool).await, 1);
}
