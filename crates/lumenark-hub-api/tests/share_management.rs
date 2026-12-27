//! End-to-end HTTP tests for M3 share management (design §2): tier and
//! expiration changes take effect on the next request, contribution counts.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use sqlx::PgPool;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn tier_change_is_enforced_on_the_next_request(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (share_id, token) = create_share(&mut client, collection, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    // comment tier: comment allowed, rating forbidden.
    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"Ann","body":"hi"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = guest_cookie(&response).expect("first contribution issues a session");
    let response = post_json(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":4}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // Owner lowers the tier to read: comments are now forbidden too.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            r#"{"tier":"read"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["tier"].as_str().unwrap(), "read");
    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"Bob","body":"hi"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // Owner raises it to comment+rate: ratings allowed again, immediately.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            r#"{"tier":"comment+rate"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json_cookie(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":4}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn expiration_extension_restores_access(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (share_id, token) = create_share(&mut client, collection, "read").await;

    // Force expiry into the past: access denied with 410.
    sqlx::query("UPDATE shares SET expires_at = now() - interval '1 hour' WHERE id = $1")
        .bind(share_id)
        .execute(&pool)
        .await
        .unwrap();
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::GONE);

    // Owner extends the expiration: access restored (spec scenario).
    let new_expiry = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            &format!(r#"{{"expires_at":"{new_expiry}"}}"#),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn patch_validation_and_unknown_share(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "C").await;
    let (share_id, _token) = create_share(&mut client, collection, "read").await;

    // Empty patch.
    let response = client
        .signed("PATCH", &format!("/api/v1/shares/{share_id}"), "{}")
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // Invalid tier.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            r#"{"tier":"admin"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // Past expiration.
    let past = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            &format!(r#"{{"expires_at":"{past}"}}"#),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    // Unknown share.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{}", uuid::Uuid::new_v4()),
            r#"{"tier":"read"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn share_list_includes_visible_contribution_counts(pool: PgPool) {
    let (mut client, _code) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (share_id, token) = create_share(&mut client, collection, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");

    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"Ann","body":"hi"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = guest_cookie(&response).expect("first contribution issues a session");
    let response = post_json_cookie(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":5}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json_cookie(
        &client,
        &format!("{base}/color-tags"),
        r#"{"author_name":"Ann","color":"blue"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = client.signed("GET", "/api/v1/shares", "").await;
    let json = body_json(response).await;
    let counts = &json[0]["contribution_counts"];
    assert_eq!(counts["comments"].as_i64().unwrap(), 1);
    assert_eq!(counts["ratings"].as_i64().unwrap(), 1);
    assert_eq!(counts["color_tags"].as_i64().unwrap(), 1);

    // Tombstoned contributions are excluded from the counts.
    sqlx::query("UPDATE comments SET tombstone = true WHERE share_id = $1")
        .bind(share_id)
        .execute(&pool)
        .await
        .unwrap();
    let response = client.signed("GET", "/api/v1/shares", "").await;
    let json = body_json(response).await;
    assert_eq!(
        json[0]["contribution_counts"]["comments"].as_i64().unwrap(),
        0
    );
    assert_eq!(
        json[0]["contribution_counts"]["ratings"].as_i64().unwrap(),
        1
    );

    // Share updates are audit-logged.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            r#"{"tier":"comment"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = client.signed("GET", "/api/v1/audit", "").await;
    let json = body_json(response).await;
    let actions: Vec<&str> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert!(
        actions.contains(&"share.update"),
        "missing share.update in {actions:?}"
    );
}
