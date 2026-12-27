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

    // Guest: contribute with a display name (browser form style). Form posts
    // redirect back to the detail page (303) and the first contribution
    // issues the guest session cookie (M3 design §3–§4).
    let base = format!("/s/{token}/photos/{photo}");
    let response = post_form(
        &client,
        &format!("{base}/comments"),
        "author_name=Happy+Client&body=Approved",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let guest_cookie = guest_cookie(&response).expect("first contribution issues a session");
    let response = post_form_cookie(
        &client,
        &format!("{base}/ratings"),
        "author_name=Happy+Client&value=5",
        Some(&guest_cookie),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);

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

/// The complete M3 sharing lifecycle in one narrative (design §9): share
/// management, guest sessions with name claiming, guest edit/delete, owner
/// moderation, expiration extension reviving a session, and photo removal.
#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn m3_sharing_lifecycle_journey(pool: PgPool) {
    // Owner: enroll, a collection with two photos + renditions, a share.
    let (mut client, _recovery) = TestClient::new(pool.clone()).await;
    let collection = create_collection(&mut client, "M3 journey").await;
    let photo1 = create_photo(&mut client, collection, "First light").await;
    let photo2 = create_photo(&mut client, collection, "Second light").await;
    upload_rendition(&mut client, photo1, "webp", &fake_webp()).await;
    upload_rendition(&mut client, photo2, "webp", &fake_webp()).await;
    let (share_id, token) = create_share(&mut client, collection, "comment+rate").await;
    let base1 = format!("/s/{token}/photos/{photo1}");

    // Guest: browse, then contribute — the first contribution claims the
    // display name and issues the guest session cookie (M3 design §3).
    let response = get_cookie(&client, &format!("/s/{token}"), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json(
        &client,
        &format!("{base1}/comments"),
        r#"{"author_name":"Ann","body":"first"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let ann = guest_cookie(&response).expect("first contribution issues a session");
    let json = body_json(response).await;
    let comment_id = json["id"].as_str().unwrap().to_string();

    // Name claiming: the same name without the cookie is impersonation.
    let response = post_json(
        &client,
        &format!("{base1}/comments"),
        r#"{"author_name":"Ann","body":"impersonation"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let json = body_json(response).await;
    assert_eq!(json["error"]["code"].as_str().unwrap(), "author_claimed");

    // A second guest uses a browser form post: 303 back to the detail page.
    let response = post_form(
        &client,
        &format!("{base1}/comments"),
        "author_name=Bob&body=second",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);

    // Guest edits their own comment: revision increments, author preserved.
    let response = post_json_cookie(
        &client,
        &format!("{base1}/comments/{comment_id}/edit"),
        r#"{"body":"first (edited)"}"#,
        Some(&ann),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["revision"].as_i64().unwrap(), 2);

    // Guest rates, then deletes their own rating (hidden flag).
    let response = post_json_cookie(
        &client,
        &format!("{base1}/ratings"),
        r#"{"author_name":"Ann","value":5}"#,
        Some(&ann),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let rating_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM ratings LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let response = post_json_cookie(
        &client,
        &format!("{base1}/ratings/{rating_id}/delete"),
        "",
        Some(&ann),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    // Owner lowers the tier to read: contributions are refused immediately,
    // then raises it back to comment+rate.
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            r#"{"tier":"read"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json_cookie(
        &client,
        &format!("{base1}/comments"),
        r#"{"author_name":"Ann","body":"tier lowered"}"#,
        Some(&ann),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            r#"{"tier":"comment+rate"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // Owner moderation: the list shows everything incl. the hidden rating;
    // hiding Ann's comment empties her from the thread, unhiding restores it.
    let response = client
        .signed(
            "GET",
            &format!("/api/v1/shares/{share_id}/contributions"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["comments"].as_array().unwrap().len(), 2);
    assert_eq!(json["ratings"].as_array().unwrap().len(), 1);
    assert!(json["ratings"][0]["hidden"].as_bool().unwrap());
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/comments/{comment_id}"),
            r#"{"hidden":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let html =
        body_text(get_cookie(&client, &format!("/s/{token}/photos/{photo1}"), None).await).await;
    assert!(
        !html.contains("first (edited)"),
        "hidden comment leaves the thread"
    );
    assert!(html.contains("second"), "Bob's comment remains");
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/contributions/comments/{comment_id}"),
            r#"{"hidden":false}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let html =
        body_text(get_cookie(&client, &format!("/s/{token}/photos/{photo1}"), None).await).await;
    assert!(html.contains("first (edited)"), "unhidden comment returns");

    // Expiration cuts access off (410); the owner extends it and the same
    // guest session works again (enforcement follows the current expiration).
    sqlx::query("UPDATE shares SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(share_id)
        .execute(&pool)
        .await
        .unwrap();
    let response = post_json_cookie(
        &client,
        &format!("{base1}/comments"),
        r#"{"author_name":"Ann","body":"late"}"#,
        Some(&ann),
    )
    .await;
    assert_eq!(response.status(), StatusCode::GONE);
    let new_expiry = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
    let response = client
        .signed(
            "PATCH",
            &format!("/api/v1/shares/{share_id}"),
            &format!(r#"{{"expires_at":"{new_expiry}"}}"#),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post_json_cookie(
        &client,
        &format!("{base1}/comments"),
        r#"{"author_name":"Ann","body":"back"}"#,
        Some(&ann),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);

    // Owner removes the second photo: it disappears from grid and detail.
    let response = client
        .signed("DELETE", &format!("/api/v1/photos/{photo2}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let html = body_text(get_cookie(&client, &format!("/s/{token}"), None).await).await;
    assert!(html.contains("First light"), "remaining photo still listed");
    assert!(
        !html.contains("Second light"),
        "removed photo leaves the grid"
    );
    let response = get_cookie(&client, &format!("/s/{token}/photos/{photo2}"), None).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The audit trail tells the whole story.
    let response = client.signed("GET", "/api/v1/audit", "").await;
    let json = body_json(response).await;
    let actions: Vec<&str> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for expected in [
        "share.create",
        "share.update",
        "comment.add",
        "comment.edit",
        "rating.set",
        "rating.delete",
        "comment.hide",
        "comment.unhide",
        "photo.remove",
    ] {
        assert!(
            actions.contains(&expected),
            "missing audit action {expected} in {actions:?}"
        );
    }
}
