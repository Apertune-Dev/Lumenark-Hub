//! End-to-end HTTP tests for desktop-client-support slice 4 (H8): files on
//! members' computers — the propagate_file_deletion project setting, Hub-
//! stamped delete_files on accepted photo tombstones, membership_ended
//! answers for former members, and the deprecated file_cache_ttl_seconds.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// Build one change record JSON payload; `extra` merges additional fields
/// (e.g. a client-sent delete_files value, which the Hub must ignore).
fn change_json(record_type: &str, tombstone: bool, extra: Value) -> Value {
    let mut change = serde_json::json!({
        "id": Uuid::new_v4(),
        "record_id": Uuid::new_v4(),
        "record_type": record_type,
        "field": null,
        "revision": 1,
        "client_timestamp": "2026-12-27T10:00:00Z",
        "payload": {"value": "x"},
        "tombstone": tombstone,
    });
    if let (Some(base), Some(extra)) = (change.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    change
}

async fn push(client: &TestClient, project: Uuid, changes: &[Value]) -> axum::response::Response {
    let body = serde_json::json!({"base_cursor": 0, "changes": changes}).to_string();
    client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await
}

/// Pull all changes; returns the changes array.
async fn pull_all(client: &TestClient, project: Uuid) -> Vec<Value> {
    let response = client
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await["changes"]
        .as_array()
        .unwrap()
        .clone()
}

async fn set_propagate(owner: &TestClient, project: Uuid, on: bool) {
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}"),
            &serde_json::json!({"propagate_file_deletion": on}).to_string(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["propagate_file_deletion"]
            .as_bool()
            .unwrap(),
        on
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn propagate_file_deletion_defaults_off_and_is_owner_only(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let member = join_with_role(&owner, project, "edit", "Bo").await;

    // New projects default to false, in create and read responses.
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert!(
        !body_json(response).await["propagate_file_deletion"]
            .as_bool()
            .unwrap()
    );

    // Only the owner can change it: a member gets 404 (owner-only route).
    let response = member
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}"),
            r#"{"propagate_file_deletion":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The owner can; the change is audit-logged with details.
    set_propagate(&owner, project, true).await;
    let response = owner.authed("GET", "/api/v1/audit", "").await;
    let audit = body_json(response).await;
    let found = audit.as_array().unwrap().iter().any(|entry| {
        entry["action"].as_str().unwrap() == "project.update"
            && entry["details"]["propagate_file_deletion"]
                .as_bool()
                .unwrap_or(false)
    });
    assert!(found, "propagate_file_deletion change must be audit-logged");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn delete_files_stamped_at_accept_time_and_setting_changes_do_not_rewrite_history(
    pool: PgPool,
) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;

    // Setting off: an accepted photo tombstone gets delete_files false.
    let response = push(&owner, project, &[change_json("photo", true, Value::Null)]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let changes = pull_all(&owner, project).await;
    assert_eq!(changes.len(), 1);
    assert!(!changes[0]["delete_files"].as_bool().unwrap());

    // Turning the setting on does not alter the earlier change.
    set_propagate(&owner, project, true).await;
    let changes = pull_all(&owner, project).await;
    assert!(!changes[0]["delete_files"].as_bool().unwrap());

    // New photo tombstones now stamp delete_files true.
    let response = push(&owner, project, &[change_json("photo", true, Value::Null)]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let changes = pull_all(&owner, project).await;
    assert_eq!(changes.len(), 2);
    assert!(!changes[0]["delete_files"].as_bool().unwrap());
    assert!(changes[1]["delete_files"].as_bool().unwrap());

    // Turning the setting off does not revoke the accepted stamp.
    set_propagate(&owner, project, false).await;
    let changes = pull_all(&owner, project).await;
    assert!(changes[1]["delete_files"].as_bool().unwrap());

    // Non-photo changes never stamp delete_files, even with the setting on.
    set_propagate(&owner, project, true).await;
    let response = push(
        &owner,
        project,
        &[
            change_json("comment", true, Value::Null),
            change_json("photo", false, Value::Null),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let changes = pull_all(&owner, project).await;
    assert!(!changes[2]["delete_files"].as_bool().unwrap());
    assert!(!changes[3]["delete_files"].as_bool().unwrap());

    // The snapshot carries the same stamps.
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{project}/snapshot"), "")
        .await;
    let snapshot = body_json(response).await;
    assert!(snapshot["changes"][1]["delete_files"].as_bool().unwrap());
    assert!(!snapshot["changes"][0]["delete_files"].as_bool().unwrap());
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn client_sent_delete_files_is_ignored(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;

    // Setting off, client claims delete_files true: the Hub ignores it.
    let response = push(
        &owner,
        project,
        &[change_json(
            "photo",
            true,
            serde_json::json!({"delete_files": true}),
        )],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let changes = pull_all(&owner, project).await;
    assert!(!changes[0]["delete_files"].as_bool().unwrap());

    // Setting on, client claims false: the Hub stamps its own value.
    set_propagate(&owner, project, true).await;
    let response = push(
        &owner,
        project,
        &[change_json(
            "photo",
            true,
            serde_json::json!({"delete_files": false}),
        )],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let changes = pull_all(&owner, project).await;
    assert!(changes[1]["delete_files"].as_bool().unwrap());
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn membership_ended_answers(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let other_project = create_project(&owner, "Q").await;
    let member = join_with_role(&owner, project, "edit", "Bo").await;
    let stranger = foreign_client(&owner, &pool).await;

    // A stranger gets 404 (no existence leak), on existing and missing
    // projects alike.
    for path in [
        format!("/api/v1/projects/{project}"),
        format!("/api/v1/projects/{}", Uuid::new_v4()),
    ] {
        let response = stranger.authed("GET", &path, "").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }

    // The owner removes the member: 403 membership_ended on project
    // requests, while the stranger still gets 404 for the same project.
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", member.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = member
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );
    // Owner-only routes answer the same for the former member.
    let response = member
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}"),
            r#"{"name":"X"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    // Sync routes too.
    let response = push(
        &member,
        project,
        &[change_json("comment", false, Value::Null)],
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    // The stranger still gets 404 for the same project.
    let response = stranger
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    // Other projects are unaffected for the former member (never a member
    // there → 404, not membership_ended).
    let response = member
        .authed("GET", &format!("/api/v1/projects/{other_project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // Re-invite restores normal answers.
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&member, &code).await.status(), StatusCode::OK);
    let response = member
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // Leaving also ends with membership_ended afterwards.
    let response = member
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/membership"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = member
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );

    // A member of a deleted project gets membership_ended; the owner of
    // the deleted project keeps 404; a stranger keeps 404.
    let member2 = join_with_role(&owner, other_project, "edit", "Cy").await;
    let response = owner
        .authed("DELETE", &format!("/api/v1/projects/{other_project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = member2
        .authed("GET", &format!("/api/v1/projects/{other_project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{other_project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = stranger
        .authed("GET", &format!("/api/v1/projects/{other_project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn deprecated_file_cache_ttl_seconds_is_accepted_and_ignored(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;

    // Create with the deprecated field: accepted, response null.
    let response = owner
        .authed(
            "POST",
            "/api/v1/projects",
            r#"{"name":"P","file_cache_ttl_seconds":3600}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    assert!(json["file_cache_ttl_seconds"].is_null());
    let project = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();

    // PATCH carrying only the deprecated field: accepted no-op, null.
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}"),
            r#"{"file_cache_ttl_seconds":60}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_json(response).await["file_cache_ttl_seconds"].is_null());

    // Reads always return null.
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert!(body_json(response).await["file_cache_ttl_seconds"].is_null());
    let response = owner.authed("GET", "/api/v1/projects", "").await;
    assert!(body_json(response).await[0]["file_cache_ttl_seconds"].is_null());
}
