//! The complete M2 vertical slice in one journey (design §11): the owner
//! enrolls, uploads, and shares; a guest browses and contributes with a
//! display name; expiration and revocation cut access off.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use sqlx::PgPool;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn complete_owner_to_guest_journey(pool: PgPool) {
    // Owner: enroll (TestClient::new), create a collection and a photo.
    let (mut client, _recovery) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "Client proof").await;
    let photo = create_photo(&mut client, collection, "Sunset over the bay").await;
    let response = upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::OK);

    // Owner: create a comment+rate share valid for 7 days.
    let (share_id, token) = create_share(&mut client, collection, "comment+rate").await;

    // Guest: browse the grid and the detail view with only the link.
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert!(html.contains("Sunset over the bay"));

    let request = Request::get(format!("/s/{token}/photos/{photo}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::OK);

    // Guest: contribute with a display name (browser form style).
    let base = format!("/s/{token}/photos/{photo}");
    let response = post_form(
        &client,
        &format!("{base}/comments"),
        "author_name=Happy+Client&body=Approved",
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let response = post_form(
        &client,
        &format!("{base}/ratings"),
        "author_name=Happy+Client&value=5",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    // Guest: the thread now shows the contribution.
    let request = Request::get(format!("/s/{token}/photos/{photo}"))
        .body(Body::empty())
        .unwrap();
    let html = body_text(client.send(request).await).await;
    assert!(html.contains("Happy Client"));
    assert!(html.contains("Approved"));

    // Owner: the audit log shows both owner and guest actions.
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
        "comment.add",
        "rating.set",
    ] {
        assert!(
            actions.contains(&expected),
            "missing audit action {expected} in {actions:?}"
        );
    }

    // Expiration cuts access off: 410.
    sqlx::query("UPDATE shares SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(share_id)
        .execute(&pool)
        .await
        .unwrap();
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::GONE);

    // A fresh share works again; revocation cuts it off: 404.
    let (share_id2, token2) = create_share(&mut client, collection, "read").await;
    let request = Request::get(format!("/s/{token2}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::OK);
    let response = client
        .signed("DELETE", &format!("/api/v1/shares/{share_id2}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let request = Request::get(format!("/s/{token2}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);
}
