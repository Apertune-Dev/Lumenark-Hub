//! End-to-end HTTP tests for M3 guest sessions & contribution lifecycle
//! (design §3–§4): session cookie issuance, display-name claiming, guest
//! edit/delete of own contributions, form 303 redirects.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::{StatusCode, header};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

/// Set up an owner with one collection, one photo with a rendition, and a
/// share of the given tier; returns (client, pool, token, photo id).
async fn setup(pool: PgPool, tier: &str) -> (TestClient, PgPool, String, Uuid) {
    let (mut client, _code) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "C").await;
    let photo = create_photo(&mut client, collection, "P").await;
    upload_rendition(&mut client, photo, "webp", &fake_webp()).await;
    let (_share, token) = create_share(&mut client, collection, tier).await;
    (client, pool, token, photo)
}

/// Post a comment as JSON; returns (response, cookie if issued).
async fn comment(
    client: &TestClient,
    base: &str,
    name: &str,
    body: &str,
    cookie: Option<&str>,
) -> (axum::response::Response, Option<String>) {
    let response = post_json_cookie(
        client,
        &format!("{base}/comments"),
        &format!(r#"{{"author_name":"{name}","body":"{body}"}}"#),
        cookie,
    )
    .await;
    let issued = guest_cookie(&response);
    (response, issued)
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn first_contribution_issues_http_only_session_cookie(pool: PgPool) {
    let (client, _pool, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    let (response, cookie) = comment(&client, &base, "Ann", "hi", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert!(
        cookie.is_some(),
        "first contribution issues a session cookie"
    );

    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        set_cookie.contains("HttpOnly"),
        "cookie is HttpOnly: {set_cookie}"
    );
    assert!(
        set_cookie.contains("SameSite=Lax"),
        "cookie is SameSite=Lax: {set_cookie}"
    );
    assert!(
        set_cookie.contains(&format!("Path=/s/{token}")),
        "cookie is scoped to the share path: {set_cookie}"
    );
    assert!(
        !set_cookie.contains("Expires"),
        "browser-session lifetime, no Expires: {set_cookie}"
    );

    // A contribution that reuses the session issues no new cookie.
    let cookie = cookie.unwrap();
    let (response, issued) = comment(&client, &base, "Ann", "again", Some(&cookie)).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert!(issued.is_none(), "existing session is not re-issued");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn display_name_is_claimed_by_the_first_session(pool: PgPool) {
    let (client, _pool, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    let (response, cookie) = comment(&client, &base, "Ann", "first", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = cookie.unwrap();

    // Same name without the cookie: impersonation rejected.
    let (response, _) = comment(&client, &base, "Ann", "impersonation", None).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "author_claimed");

    // Same name with the session cookie: accepted.
    let (response, _) = comment(&client, &base, "Ann", "second", Some(&ann_cookie)).await;
    assert_eq!(response.status(), StatusCode::CREATED);

    // Cookie presented with a different author_name: mismatch rejected.
    let (response, _) = comment(&client, &base, "Ann2", "mismatch", Some(&ann_cookie)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "author_mismatch");

    // A garbage cookie value: invalid session rejected.
    let (response, _) = comment(&client, &base, "Ann", "garbage", Some("deadbeef")).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "invalid_session");

    // A different display name is a different guest: accepted.
    let (response, _) = comment(&client, &base, "Bob", "bob was here", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn session_enforcement_follows_the_share_expiration(pool: PgPool) {
    let (mut client, pool, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    let (response, cookie) = comment(&client, &base, "Ann", "hi", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = cookie.unwrap();

    // Force the share expired: the session no longer helps (410 from the
    // share middleware, before any session check).
    sqlx::query("UPDATE shares SET expires_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    let (response, _) = comment(&client, &base, "Ann", "late", Some(&ann_cookie)).await;
    assert_eq!(response.status(), StatusCode::GONE);

    // Owner extends the share: the same session works again (design §3:
    // enforcement follows the share's current expiration).
    let share_id: Uuid = sqlx::query_scalar("SELECT id FROM shares LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let new_expiry = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            &format!(r#"{{"expires_at":"{new_expiry}"}}"#),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let (response, _) = comment(&client, &base, "Ann", "back", Some(&ann_cookie)).await;
    assert_eq!(response.status(), StatusCode::CREATED);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn guest_edits_their_own_comment(pool: PgPool) {
    let (mut client, pool, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    let (response, cookie) = comment(&client, &base, "Ann", "original", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = cookie.unwrap();
    let json = body_json(response).await;
    let comment_id = json["id"].as_str().unwrap().to_string();
    let edit_path = format!("{base}/comments/{comment_id}/edit");

    // No cookie: session required.
    let response = post_json(&client, &edit_path, r#"{"body":"edited"}"#).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "session_required");

    // Garbage cookie: invalid session.
    let response = post_json_cookie(
        &client,
        &edit_path,
        r#"{"body":"edited"}"#,
        Some("deadbeef"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "invalid_session");

    // Another guest's session cannot edit Ann's comment.
    let (response, bob_cookie) = comment(&client, &base, "Bob", "bob comment", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let response = post_json_cookie(
        &client,
        &edit_path,
        r#"{"body":"hijacked"}"#,
        Some(&bob_cookie.unwrap()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The author edits their own comment: revision increments, author and
    // created_at are preserved.
    let created_at: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT created_at FROM comments WHERE id = $1")
            .bind(Uuid::parse_str(&comment_id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    let response = post_json_cookie(
        &client,
        &edit_path,
        r#"{"body":"edited body"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["revision"].as_i64().unwrap(), 2);
    let (author, body, revision, created_after): (
        String,
        String,
        i32,
        chrono::DateTime<chrono::Utc>,
    ) = sqlx::query_as(
        "SELECT author_name, body, revision, created_at FROM comments WHERE id = $1",
    )
    .bind(Uuid::parse_str(&comment_id).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(author, "Ann");
    assert_eq!(body, "edited body");
    assert_eq!(revision, 2);
    assert_eq!(created_after, created_at, "created_at preserved");

    // Unknown comment: 404.
    let response = post_json_cookie(
        &client,
        &format!("{base}/comments/{}/edit", Uuid::new_v4()),
        r#"{"body":"x"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // Editing a tombstoned comment is not allowed (design §4).
    let response = post_json_cookie(
        &client,
        &format!("{base}/comments/{comment_id}/delete"),
        "",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json_cookie(
        &client,
        &edit_path,
        r#"{"body":"zombie"}"#,
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The edit is audit-logged.
    let response = client.signed("GET", "/api/v1/audit", "").await;
    let json = body_json(response).await;
    let actions: Vec<&str> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert!(
        actions.contains(&"comment.edit"),
        "missing comment.edit in {actions:?}"
    );
    assert!(
        actions.contains(&"comment.delete"),
        "missing comment.delete in {actions:?}"
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn guest_deletes_their_own_comment(pool: PgPool) {
    let (mut client, pool, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");

    let (response, cookie) = comment(&client, &base, "Ann", "delete me", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = cookie.unwrap();
    let json = body_json(response).await;
    let comment_id = json["id"].as_str().unwrap().to_string();
    let delete_path = format!("{base}/comments/{comment_id}/delete");

    // No cookie: session required.
    let response = post_json(&client, &delete_path, "").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "session_required");

    // Another guest cannot delete Ann's comment.
    let (response, bob_cookie) = comment(&client, &base, "Bob", "bob comment", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let response = post_json_cookie(&client, &delete_path, "", Some(&bob_cookie.unwrap())).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The author deletes their own comment: tombstone, hidden from thread.
    let response = post_json_cookie(&client, &delete_path, "", Some(&ann_cookie)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["deleted"].as_bool().unwrap());
    let tombstone: bool = sqlx::query_scalar("SELECT tombstone FROM comments WHERE id = $1")
        .bind(Uuid::parse_str(&comment_id).unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(tombstone, "row is tombstoned, not hard-deleted");

    let response = get_cookie(&client, &format!("/s/{token}/photos/{photo}"), None).await;
    let html = body_text(response).await;
    assert!(
        !html.contains("delete me"),
        "tombstoned comment hidden from thread"
    );
    assert!(html.contains("bob comment"), "other comments still visible");

    // Visible contribution counts exclude the tombstone.
    let response = client.signed("GET", "/api/v1/shares", "").await;
    let json = body_json(response).await;
    assert_eq!(
        json[0]["contribution_counts"]["comments"].as_i64().unwrap(),
        1
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn guest_deletes_their_own_rating_and_color_tag(pool: PgPool) {
    let (mut client, pool, token, photo) = setup(pool, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");

    // Ann claims her name with a comment, then rates and tags.
    let (response, cookie) = comment(&client, &base, "Ann", "hi", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann_cookie = cookie.unwrap();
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

    let rating_id: Uuid = sqlx::query_scalar("SELECT id FROM ratings LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let tag_id: Uuid = sqlx::query_scalar("SELECT id FROM color_tags LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    // No cookie: session required.
    let response = post_json(&client, &format!("{base}/ratings/{rating_id}/delete"), "").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "session_required");

    // Another guest cannot delete Ann's rating.
    let (response, bob_cookie) = comment(&client, &base, "Bob", "bob", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let response = post_json_cookie(
        &client,
        &format!("{base}/ratings/{rating_id}/delete"),
        "",
        Some(&bob_cookie.unwrap()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The author deletes their own rating and color tag: hidden flags set.
    let response = post_json_cookie(
        &client,
        &format!("{base}/ratings/{rating_id}/delete"),
        "",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json_cookie(
        &client,
        &format!("{base}/color-tags/{tag_id}/delete"),
        "",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let hidden: bool = sqlx::query_scalar("SELECT hidden FROM ratings WHERE id = $1")
        .bind(rating_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hidden, "rating is hidden, not hard-deleted");
    let hidden: bool = sqlx::query_scalar("SELECT hidden FROM color_tags WHERE id = $1")
        .bind(tag_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hidden, "color tag is hidden, not hard-deleted");

    // Visible contribution counts exclude the hidden rows.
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
    assert_eq!(
        json[0]["contribution_counts"]["comments"].as_i64().unwrap(),
        2
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn form_posts_redirect_back_to_the_detail_page(pool: PgPool) {
    let (client, _pool, token, photo) = setup(pool, "comment+rate").await;
    let base = format!("/s/{token}/photos/{photo}");
    let detail = format!("/s/{token}/photos/{photo}");

    // Form comment: 303 + session cookie.
    let response = post_form(
        &client,
        &format!("{base}/comments"),
        "author_name=Ann&body=hello",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers().get(header::LOCATION).unwrap(), &detail);
    let ann_cookie = guest_cookie(&response).unwrap();

    // JSON comment: JSON response, no redirect.
    let (response, _) = comment(&client, &base, "Bob", "json client", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert!(response.headers().get(header::LOCATION).is_none());

    // Form edit with the session cookie: 303 back to the detail page.
    let json = body_json(
        comment(&client, &base, "Ann", "second", Some(&ann_cookie))
            .await
            .0,
    )
    .await;
    let comment_id = json["id"].as_str().unwrap();
    let response = post_form_cookie(
        &client,
        &format!("{base}/comments/{comment_id}/edit"),
        "body=edited+via+form",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers().get(header::LOCATION).unwrap(), &detail);

    // Form delete with the session cookie: 303 back to the detail page.
    let response = post_form_cookie(
        &client,
        &format!("{base}/comments/{comment_id}/delete"),
        "",
        Some(&ann_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers().get(header::LOCATION).unwrap(), &detail);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn detail_page_shows_edit_forms_only_for_own_comments(pool: PgPool) {
    let (client, _pool, token, photo) = setup(pool, "comment").await;
    let base = format!("/s/{token}/photos/{photo}");
    let detail = format!("/s/{token}/photos/{photo}");

    let (response, ann_cookie) = comment(&client, &base, "Ann", "ann comment", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let (response, _bob_cookie) = comment(&client, &base, "Bob", "bob comment", None).await;
    assert_eq!(response.status(), StatusCode::CREATED);

    // Without a session cookie: no edit/delete forms.
    let response = get_cookie(&client, &detail, None).await;
    let html = body_text(response).await;
    assert!(
        !html.contains("Save edit"),
        "no edit forms without a session"
    );
    assert!(!html.contains("Delete my comment"));

    // With Ann's session cookie: edit/delete forms on Ann's comment only.
    let response = get_cookie(&client, &detail, Some(&ann_cookie.unwrap())).await;
    let html = body_text(response).await;
    assert_eq!(
        html.matches("Save edit").count(),
        1,
        "exactly one editable comment (Ann's own)"
    );
    assert_eq!(html.matches("Delete my comment").count(), 1);
}
