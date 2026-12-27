//! End-to-end HTTP tests for M3 slice 4 (design §4–§5): owner moderation
//! (contribution lists including hidden rows, hide/unhide with audit) and
//! photo soft-removal (gallery-wide 404s, idempotent delete, audit).
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

/// Set up an owner with one collection, one photo with a rendition, and a
/// share of the given tier; returns (client, pool, share id, token, photo id).
async fn setup(pool: PgPool, tier: &str) -> (TestClient, PgPool, Uuid, String, Uuid) {
    let (mut client, _code) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (share_id, token) = create_share(&mut client, collection, tier).await;
    (client, pool, share_id, token, photo)
}

/// Post a comment as JSON; returns (status, body json, cookie if issued).
async fn comment(
    client: &TestClient,
    base: &str,
    name: &str,
    body: &str,
    cookie: Option<&str>,
) -> (StatusCode, serde_json::Value, Option<String>) {
    let response = post_json_cookie(
        client,
        &format!("{base}/comments"),
        &format!(r#"{{"author_name":"{name}","body":"{body}"}}"#),
        cookie,
    )
    .await;
    let status = response.status();
    let issued = guest_cookie(&response);
    let json = if status.is_success() {
        body_json(response).await
    } else {
        serde_json::Value::Null
    };
    (status, json, issued)
}

/// Audit actions of the owner, via the signed audit endpoint.
async fn audit_actions(client: &mut TestClient) -> Vec<String> {
    let response = client.signed("GET", "/api/v1/audit", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    json.as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap().to_string())
        .collect()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn owner_lists_contributions_including_hidden(pool: PgPool) {
    let (mut client, pool, share_id, token, photo) = setup(pool, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");

    // Ann contributes all three kinds; Bob adds a second comment.
    let (status, json, ann_cookie) = comment(&client, &base, "Ann", "ann comment", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let ann_cookie = ann_cookie.unwrap();
    let ann_comment_id = json["id"].as_str().unwrap().to_string();
    let response = post_json_cookie(
        &client,
        &format!("{base}/ratings"),
        r#"{"author_name":"Ann","value":4}"#,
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
    let (status, _, _) = comment(&client, &base, "Bob", "bob comment", None).await;
    assert_eq!(status, StatusCode::CREATED);

    // The owner's moderation list shows everything with flags.
    let response = client
        .signed(
            "GET",
            &format!("/api/v1/shares/{share_id}/contributions"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["share_id"].as_str().unwrap(), share_id.to_string());
    assert_eq!(json["comments"].as_array().unwrap().len(), 2);
    assert_eq!(json["ratings"].as_array().unwrap().len(), 1);
    assert_eq!(json["color_tags"].as_array().unwrap().len(), 1);
    let ann = json["comments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["author_name"].as_str().unwrap() == "Ann")
        .unwrap();
    assert_eq!(ann["body"].as_str().unwrap(), "ann comment");
    assert!(!ann["tombstone"].as_bool().unwrap());
    assert_eq!(ann["revision"].as_i64().unwrap(), 1);
    assert!(!json["ratings"][0]["hidden"].as_bool().unwrap());
    assert_eq!(json["ratings"][0]["value"].as_i64().unwrap(), 4);
    assert_eq!(json["color_tags"][0]["color"].as_str().unwrap(), "blue");

    // A guest-deleted (tombstoned) comment remains listed with its flag.
    let response = post_json_cookie(
        &client,
        &format!("{base}/comments/{ann_comment_id}/delete"),
        "",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = client
        .signed(
            "GET",
            &format!("/api/v1/shares/{share_id}/contributions"),
            "",
        )
        .await;
    let json = body_json(response).await;
    assert_eq!(json["comments"].as_array().unwrap().len(), 2);
    let ann = json["comments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["author_name"].as_str().unwrap() == "Ann")
        .unwrap();
    assert!(ann["tombstone"].as_bool().unwrap());

    // Foreign user and unknown share: 404 (no existence leak).
    let mut foreign = foreign_client(&client, &pool).await;
    let response = foreign
        .signed(
            "GET",
            &format!("/api/v1/shares/{share_id}/contributions"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = client
        .signed(
            "GET",
            &format!("/api/v1/shares/{}/contributions", Uuid::new_v4()),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn owner_hides_and_unhides_contributions(pool: PgPool) {
    let (mut client, pool, share_id, token, photo) = setup(pool, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");

    let (status, json, ann_cookie) = comment(&client, &base, "Ann", "moderate me", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let ann_cookie = ann_cookie.unwrap();
    let comment_id = json["id"].as_str().unwrap().to_string();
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
        r#"{"author_name":"Ann","color":"red"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let rating_id: Uuid = sqlx::query_scalar("SELECT id FROM ratings LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let tag_id: Uuid = sqlx::query_scalar("SELECT id FROM color_tags LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    // Hide the comment: tombstone set, thread and counts exclude it.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/comments/{comment_id}"),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["hidden"].as_bool().unwrap());
    assert_eq!(json["kind"].as_str().unwrap(), "comments");
    let tombstone: bool = sqlx::query_scalar("SELECT tombstone FROM comments WHERE id = $1")
        .bind(Uuid::parse_str(&comment_id).unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(tombstone);
    let response = get_cookie(&client, &format!("/s/{token}/photos/{photo}"), None).await;
    let html = body_text(response).await;
    assert!(
        !html.contains("moderate me"),
        "hidden comment leaves the thread"
    );
    let response = client.signed("GET", "/api/v1/shares", "").await;
    let json = body_json(response).await;
    assert_eq!(
        json[0]["contribution_counts"]["comments"].as_i64().unwrap(),
        0
    );

    // Unhide: restored everywhere.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/comments/{comment_id}"),
            r#"{"hidden":false}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = get_cookie(&client, &format!("/s/{token}/photos/{photo}"), None).await;
    let html = body_text(response).await;
    assert!(html.contains("moderate me"), "unhidden comment returns");

    // Hide the rating and the color tag (hidden flag, not tombstone).
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/ratings/{rating_id}"),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/color_tags/{tag_id}"),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let hidden: bool = sqlx::query_scalar("SELECT hidden FROM ratings WHERE id = $1")
        .bind(rating_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hidden);
    let hidden: bool = sqlx::query_scalar("SELECT hidden FROM color_tags WHERE id = $1")
        .bind(tag_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hidden);
    let response = client.signed("GET", "/api/v1/shares", "").await;
    let json = body_json(response).await;
    assert_eq!(
        json[0]["contribution_counts"]["ratings"].as_i64().unwrap(),
        0
    );
    assert_eq!(
        json[0]["contribution_counts"]["color_tags"]
            .as_i64()
            .unwrap(),
        0
    );
    // The moderation list still shows them, flagged.
    let response = client
        .signed(
            "GET",
            &format!("/api/v1/shares/{share_id}/contributions"),
            "",
        )
        .await;
    let json = body_json(response).await;
    assert!(json["ratings"][0]["hidden"].as_bool().unwrap());
    assert!(json["color_tags"][0]["hidden"].as_bool().unwrap());

    // Audit trail: hide and unhide actions with the contribution as target.
    let actions = audit_actions(&mut client).await;
    for expected in [
        "comment.hide",
        "comment.unhide",
        "rating.hide",
        "color_tag.hide",
    ] {
        assert!(
            actions.iter().any(|a| a == expected),
            "missing {expected} in {actions:?}"
        );
    }

    // Invalid kind, unknown contribution, foreign user: 400/404.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/widgets/{comment_id}"),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/comments/{}", Uuid::new_v4()),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let mut foreign = foreign_client(&client, &pool).await;
    let response = foreign
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/comments/{comment_id}"),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    // The foreign attempt did not modify the contribution.
    let tombstone: bool = sqlx::query_scalar("SELECT tombstone FROM comments WHERE id = $1")
        .bind(Uuid::parse_str(&comment_id).unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        !tombstone,
        "foreign hide attempt left the comment untouched"
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn photo_removal_hides_it_from_the_gallery(pool: PgPool) {
    let (mut client, pool, _share_id, token, photo_a) = setup(pool, "comment+rate").await;
    // A second photo that stays visible.
    let collection: Uuid = sqlx::query_scalar("SELECT collection_id FROM photos WHERE id = $1")
        .bind(photo_a)
        .fetch_one(&pool)
        .await
        .unwrap();
    let photo_b = create_photo(&mut client, collection, "B stays").await;
    upload_rendition(&mut client, photo_b, "webp", &fake_webp()).await;
    let base_a = format!("/s/{token}/photos/{photo_a}");

    // Ann comments on photo A.
    let (status, json, ann_cookie) = comment(&client, &base_a, "Ann", "on A", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let ann_cookie = ann_cookie.unwrap();
    let comment_id = json["id"].as_str().unwrap().to_string();

    // Sanity: the grid shows both photos before removal.
    let response = get_cookie(&client, &format!("/s/{token}"), None).await;
    let html = body_text(response).await;
    assert!(
        html.contains("alt=\"P\""),
        "grid shows photo A before removal"
    );
    assert!(html.contains("B stays"));

    // Owner soft-removes photo A.
    let response = client
        .signed("DELETE", &format!("/api/v1/photos/{photo_a}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let removed_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT removed_at FROM photos WHERE id = $1")
            .bind(photo_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(removed_at.is_some(), "removed_at tombstone set");

    // Grid lists only photo B (titles render as img alt text).
    let response = get_cookie(&client, &format!("/s/{token}"), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_text(response).await;
    assert!(!html.contains("alt=\"P\""), "removed photo leaves the grid");
    assert!(
        !html.contains(&format!("/s/{token}/photos/{photo_a}")),
        "removed photo's detail link leaves the grid"
    );
    assert!(html.contains("B stays"), "other photos remain");

    // Detail, rendition, and all contribution endpoints 404 photo A.
    let response = get_cookie(&client, &base_a, None).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = get_cookie(
        &client,
        &format!("/s/{token}/renditions/{photo_a}.webp"),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let (status, _, _) = comment(&client, &base_a, "Bob", "late", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let response = post_json_cookie(
        &client,
        &format!("{base_a}/comments/{comment_id}/edit"),
        r#"{"body":"zombie"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = post_json_cookie(
        &client,
        &format!("{base_a}/comments/{comment_id}/delete"),
        "",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // Photo B is unaffected.
    let response = get_cookie(&client, &format!("/s/{token}/photos/{photo_b}"), None).await;
    assert_eq!(response.status(), StatusCode::OK);

    // Idempotent: a second delete is still 204 and does not re-audit.
    let response = client
        .signed("DELETE", &format!("/api/v1/photos/{photo_a}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let actions = audit_actions(&mut client).await;
    assert_eq!(
        actions.iter().filter(|a| *a == "photo.remove").count(),
        1,
        "photo.remove audited once in {actions:?}"
    );

    // Rendition rows and files remain (M4/M6 cleanup); the contribution
    // remains listed for moderation.
    let renditions: i64 = sqlx::query_scalar("SELECT count(*) FROM renditions WHERE photo_id = $1")
        .bind(photo_a)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(renditions, 1, "rendition row remains after soft remove");
    let response = client
        .signed(
            "GET",
            &format!("/api/v1/shares/{_share_id}/contributions"),
            "",
        )
        .await;
    let json = body_json(response).await;
    assert_eq!(json["comments"].as_array().unwrap().len(), 1);

    // Foreign user and unknown photo: 404; the foreign attempt removes nothing.
    let mut foreign = foreign_client(&client, &pool).await;
    let response = foreign
        .signed("DELETE", &format!("/api/v1/photos/{photo_b}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let removed_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT removed_at FROM photos WHERE id = $1")
            .bind(photo_b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        removed_at.is_none(),
        "foreign delete left photo B untouched"
    );
    let response = client
        .signed("DELETE", &format!("/api/v1/photos/{}", Uuid::new_v4()), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
