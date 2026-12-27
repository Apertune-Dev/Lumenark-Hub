//! End-to-end HTTP tests for guest contributions (M2 design §6): tier
//! enforcement on direct API calls, validation, upserts, form posts,
//! rate limiting.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

/// Set up an owner with one collection, one photo with a rendition, and a
/// share of the given tier; returns (client, token, photo id).
async fn setup(pool: PgPool, tier: &str) -> (TestClient, String, Uuid) {
    let (mut client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (_share, token) = create_share(&mut client, collection, tier).await;
    (client, token, photo)
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn read_share_rejects_all_contributions(pool: PgPool) {
    let (client, token, photo) = setup(pool, "read").await;
    let base = format!("/s/{token}/photos/{photo}");

    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"Ann","body":"hi"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "forbidden");

    let response = post_json(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":4}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = post_json(
        &client,
        &format!("{base}/color-tags"),
        r#"{"author_name":"Ann","color":"blue"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The detail page shows the read-only note and no forms.
    let request = Request::get(format!("/s/{token}/photos/{photo}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    let html = body_text(response).await;
    assert!(html.contains("read-only"));
    assert!(!html.contains("<form"));
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn comment_share_allows_comments_but_not_ratings(pool: PgPool) {
    let (client, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"Ann","body":"Nice!"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);

    let response = post_json(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":4}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = post_json(
        &client,
        &format!("{base}/color-tags"),
        r#"{"author_name":"Ann","color":"blue"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn comment_plus_rate_allows_everything_and_upserts(pool: PgPool) {
    let (client, token, photo) = setup(pool, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");

    // Rating insert, then update: same author upserts, revision increments.
    // The first contribution claims the display name and issues a guest
    // session cookie (M3 design §3); later posts must present it.
    let response = post_json(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":4}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let ann_cookie = guest_cookie(&response).expect("first contribution issues a session");
    let json = body_json(response).await;
    assert_eq!(json["value"].as_i64().unwrap(), 4);
    assert_eq!(json["revision"].as_i64().unwrap(), 1);

    let response = post_json_cookie(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":5}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["value"].as_i64().unwrap(), 5);
    assert_eq!(json["revision"].as_i64().unwrap(), 2);

    // A different author gets their own annotation (ADR-007).
    let response = post_json(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Bob","value":2}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["revision"].as_i64().unwrap(), 1);

    // Color tag insert + update (Ann's session cookie required).
    let response = post_json_cookie(
        &client,
        &format!("{base}/color-tags"),
        r#"{"author_name":"Ann","color":"blue"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["color"].as_str().unwrap(), "blue");
    let response = post_json_cookie(
        &client,
        &format!("{base}/color-tags"),
        r#"{"author_name":"Ann","color":"red"}"#,
        Some(&ann_cookie),
    )
    .await;
    let json = body_json(response).await;
    assert_eq!(json["color"].as_str().unwrap(), "red");
    assert_eq!(json["revision"].as_i64().unwrap(), 2);

    // Validation failures.
    let response = post_json(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":7}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = post_json(
        &client,
        &format!("{base}/color-tags"),
        r#"{"author_name":"Ann","color":"mauve"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"","body":"hi"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = post_json(
        &client,
        &format!("{base}/comments"),
        r#"{"author_name":"Ann","body":""}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Unknown photo -> 404.
    let response = post_json(
        &client,
        &format!("/s/{token}/photos/{}/comments", Uuid::new_v4()),
        r#"{"author_name":"Ann","body":"hi"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn browser_form_posts_work_and_thread_renders(pool: PgPool) {
    let (client, token, photo) = setup(pool, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");

    // Browser-style form post (urlencoded), no JavaScript involved.
    // Form posts redirect back to the detail page (303, M3 design §4) and
    // the first one issues the guest session cookie.
    let response = post_form(
        &client,
        &format!("{base}/comments"),
        "author_name=Ann+Lee&body=Beautiful+shot",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response
            .headers()
            .get(axum::http::header::LOCATION)
            .unwrap(),
        &format!("/s/{token}/photos/{photo}")
    );
    let ann_cookie = guest_cookie(&response).expect("first contribution issues a session");

    let response = post_form_cookie(
        &client,
        &format!("{base}/ratings"),
        "author_name=Ann+Lee&value=5",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);

    // The detail page renders the thread and the tier-gated forms.
    let request = Request::get(format!("/s/{token}/photos/{photo}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert!(html.contains("Ann Lee"), "thread shows the display name");
    assert!(html.contains("Beautiful shot"), "thread shows the comment");
    assert!(html.contains("<form"), "comment+rate share renders forms");
    assert!(html.contains("Your name"), "forms ask for the display name");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn contribution_rate_limit_returns_429(pool: PgPool) {
    let (mut client, _code) = TestClient::with_contribution_limit(pool, 2).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (_share, token) = create_share(&mut client, collection, "comment").await;
    let path = format!("/s/{token}/photos/{photo}/comments");

    let mut statuses = Vec::new();
    for i in 0..4 {
        // Distinct display names: each post is a fresh name claim, so only
        // the rate limiter (not name claiming) can reject them.
        let body = format!(r#"{{"author_name":"Ann{i}","body":"c{i}"}}"#);
        statuses.push(post_json(&client, &path, &body).await.status());
    }
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "expected a 429 among {statuses:?}"
    );
}
