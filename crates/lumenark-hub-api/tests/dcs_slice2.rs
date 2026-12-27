//! End-to-end HTTP tests for desktop-client-support slice 2 (H1): project
//! invitation join with a new identity, the Hub-owner distinction and its
//! guards, per-user membership (a member's second key), leaving, and ended-
//! membership records with re-invite revival.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// POST a join request (public route, no Authorization header).
async fn join(
    client: &TestClient,
    code: &str,
    api_key: &str,
    display_name: &str,
) -> axum::response::Response {
    let body = serde_json::json!({
        "code": code,
        "api_key": api_key,
        "label": "joined-device",
        "display_name": display_name,
    })
    .to_string();
    let request = Request::post("/api/v1/projects/invitations/join")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    client.send(request).await
}

/// A client handle for an arbitrary API key against the same app.
fn key_client(client: &TestClient, api_key: String, key_id: Uuid) -> TestClient {
    TestClient {
        app: client.app.clone(),
        api_key,
        key_id,
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn join_creates_identity_and_validates_codes(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let code = create_invite_code(&owner, project).await;

    // Wrong code: 403 invalid_code, no user created.
    let response = join(&owner, "ZZZZZZZZZZZZZZZZZZZZ", &generate_api_key(), "Bo").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "invalid_code"
    );

    // Valid code: 200 with key_id + project_id.
    let api_key = generate_api_key();
    let response = join(&owner, &code, &api_key, "Bo").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let key_id = Uuid::parse_str(json["key_id"].as_str().unwrap()).unwrap();
    assert_eq!(
        Uuid::parse_str(json["project_id"].as_str().unwrap()).unwrap(),
        project
    );

    // The joined key works and sees the project with the display name.
    let joiner = key_client(&owner, api_key, key_id);
    let response = joiner.authed("GET", "/api/v1/projects", "").await;
    let projects = body_json(response).await;
    assert_eq!(projects.as_array().unwrap().len(), 1);
    let response = owner
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/collaborators"),
            "",
        )
        .await;
    let collaborators = body_json(response).await;
    assert_eq!(collaborators.as_array().unwrap().len(), 1);
    assert_eq!(collaborators[0]["display_name"].as_str().unwrap(), "Bo");

    // Used code: 403 invalid_code.
    let response = join(&owner, &code, &generate_api_key(), "Cyo").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // Expired code: 403 invalid_code (expiry forced at the db layer).
    let code2 = create_invite_code(&owner, project).await;
    sqlx::query("UPDATE project_invite_codes SET expires_at = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    let response = join(&owner, &code2, &generate_api_key(), "Cyo").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "invalid_code"
    );

    // A registered key cannot be reused for a join: 400.
    let code3 = create_invite_code(&owner, project).await;
    let response = join(&owner, &code3, &joiner.api_key, "Cyo").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn two_simultaneous_joins_with_one_code_exactly_one_wins(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let code = create_invite_code(&owner, project).await;

    let key_a = generate_api_key();
    let key_b = generate_api_key();
    let body_a = serde_json::json!({
        "code": code, "api_key": key_a, "label": "a", "display_name": "A",
    })
    .to_string();
    let body_b = serde_json::json!({
        "code": code, "api_key": key_b, "label": "b", "display_name": "B",
    })
    .to_string();
    let req_a = Request::post("/api/v1/projects/invitations/join")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body_a))
        .unwrap();
    let req_b = Request::post("/api/v1/projects/invitations/join")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body_b))
        .unwrap();
    let (res_a, res_b) = tokio::join!(
        owner.app.clone().oneshot(req_a),
        owner.app.clone().oneshot(req_b)
    );
    let res_a = res_a.unwrap();
    let res_b = res_b.unwrap();
    let statuses = [res_a.status(), res_b.status()];
    assert_eq!(
        statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "exactly one join must succeed, got {statuses:?}"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::FORBIDDEN)
            .count(),
        1,
        "the loser must be rejected, got {statuses:?}"
    );

    // Exactly one user was created (owner + one joiner) and one active
    // membership row exists.
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 2);
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_collaborators WHERE project_id = $1 AND ended_at IS NULL",
    )
    .bind(project)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active, 1);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn joined_user_is_isolated_and_cannot_reach_owner_capabilities(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let other_project = create_project(&owner, "Q").await;
    let code = create_invite_code(&owner, project).await;
    let api_key = generate_api_key();
    let response = join(&owner, &code, &api_key, "Bo").await;
    assert_eq!(response.status(), StatusCode::OK);
    let key_id = Uuid::parse_str(body_json(response).await["key_id"].as_str().unwrap()).unwrap();
    let joiner = key_client(&owner, api_key, key_id);

    // Owner-only capabilities: 403 forbidden.
    let expires = (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339();
    let share_body = serde_json::json!({
        "collection_id": Uuid::new_v4(),
        "tier": "read",
        "expires_at": expires,
    })
    .to_string();
    for (method, path, body) in [
        ("GET", "/api/v1/audit".to_string(), String::new()),
        (
            "POST",
            "/api/v1/projects".to_string(),
            r#"{"name":"X"}"#.to_string(),
        ),
        (
            "POST",
            "/api/v1/collections".to_string(),
            r#"{"name":"X"}"#.to_string(),
        ),
        ("POST", "/api/v1/shares".to_string(), share_body),
    ] {
        let response = joiner.authed(method, &path, &body).await;
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "{method} {path} must be forbidden for a joined user"
        );
        assert_eq!(
            body_json(response).await["error"]["code"].as_str().unwrap(),
            "forbidden"
        );
    }

    // Other projects stay invisible (404), and the project list shows only
    // the joined project.
    let response = joiner
        .authed("GET", &format!("/api/v1/projects/{other_project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = joiner.authed("GET", "/api/v1/projects", "").await;
    let projects = body_json(response).await;
    assert_eq!(projects.as_array().unwrap().len(), 1);

    // No shares of the owner are visible to the joiner.
    let response = joiner.authed("GET", "/api/v1/shares", "").await;
    assert!(body_json(response).await.as_array().unwrap().is_empty());

    // Pairing is allowed but only pairs more computers with the joiner
    // themselves — never with the owner.
    let (second_key, second_key_id) = pair_second_key(&joiner).await;
    let second = key_client(
        &joiner,
        second_key,
        Uuid::parse_str(&second_key_id).unwrap(),
    );
    // The second computer shares the joiner's project access ...
    let response = second
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    // ... but gains no owner capabilities.
    let response = second.authed("GET", "/api/v1/audit", "").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = second
        .authed("POST", "/api/v1/projects", r#"{"name":"X"}"#)
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn second_key_shares_access_and_loses_it_on_leave_or_removal(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let code = create_invite_code(&owner, project).await;
    let api_key = generate_api_key();
    let response = join(&owner, &code, &api_key, "Bo").await;
    assert_eq!(response.status(), StatusCode::OK);
    let key_id = Uuid::parse_str(body_json(response).await["key_id"].as_str().unwrap()).unwrap();
    let joiner = key_client(&owner, api_key, key_id);

    // A second paired key has the same access (membership is per user).
    let (second_key, second_key_id) = pair_second_key(&joiner).await;
    let second = key_client(
        &joiner,
        second_key,
        Uuid::parse_str(&second_key_id).unwrap(),
    );
    for c in [&joiner, &second] {
        let response = c
            .authed("GET", &format!("/api/v1/projects/{project}"), "")
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    // The owner removes the member (via the first key): both keys lose
    // access immediately, and the ended record is kept.
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{key_id}"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    for c in [&joiner, &second] {
        let response = c
            .authed("GET", &format!("/api/v1/projects/{project}"), "")
            .await;
        // H8 (slice 4): former members get 403 membership_ended — the
        // only answer that tells a client its access has ended.
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            body_json(response).await["error"]["code"].as_str().unwrap(),
            "membership_ended"
        );
        let response = c.authed("GET", "/api/v1/projects", "").await;
        assert!(body_json(response).await.as_array().unwrap().is_empty());
    }
    let ended: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_collaborators
         WHERE project_id = $1 AND ended_at IS NOT NULL",
    )
    .bind(project)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ended, 1, "the ended membership record must be kept");

    // Re-invite restores normal access for the whole user (both keys).
    let code2 = create_invite_code(&owner, project).await;
    let response = redeem_invite(&joiner, &code2).await;
    assert_eq!(response.status(), StatusCode::OK);
    for c in [&joiner, &second] {
        let response = c
            .authed("GET", &format!("/api/v1/projects/{project}"), "")
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    // Leaving ends the membership for the whole user again.
    let response = second
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/membership"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    for c in [&joiner, &second] {
        let response = c
            .authed("GET", &format!("/api/v1/projects/{project}"), "")
            .await;
        // H8 (slice 4): 403 membership_ended for the former member.
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            body_json(response).await["error"]["code"].as_str().unwrap(),
            "membership_ended"
        );
    }

    // The owner cannot leave their own project: 400. A stranger gets 404.
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/membership"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let stranger = foreign_client(&owner, &pool).await;
    let response = stranger
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/membership"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
