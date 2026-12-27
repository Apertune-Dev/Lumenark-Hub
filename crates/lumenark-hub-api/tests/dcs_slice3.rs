//! End-to-end HTTP tests for desktop-client-support slice 3 (H3): member
//! roles — the push capability matrix per record type, mixed batches,
//! push-time role checks (downgrade between edit and push), invite-code
//! roles, the owner-only role PATCH, role fields in responses, and the
//! edit-role requirement for file-request uploads.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// Build one change record JSON payload of the given record type.
fn change_json(record_type: &str, tombstone: bool) -> Value {
    serde_json::json!({
        "id": Uuid::new_v4(),
        "record_id": Uuid::new_v4(),
        "record_type": record_type,
        "field": null,
        "revision": 1,
        "client_timestamp": "2026-12-27T10:00:00Z",
        "payload": {"value": "x"},
        "tombstone": tombstone,
    })
}

/// Push a batch; returns the raw response.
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

/// The per-change status strings of a push response, in request order.
async fn push_statuses(response: axum::response::Response) -> Vec<String> {
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    json["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap().to_string())
        .collect()
}

const RECORD_TYPES: [&str; 8] = [
    "photo",
    "comment",
    "rating",
    "color_tag",
    "keyword",
    "metadata_field",
    "edit_graph",
    "project",
];

/// Expected push result per role and record type (H3 capability map).
fn expected_status(role: &str, record_type: &str) -> &'static str {
    match role {
        "view" => "forbidden",
        "comment+rate" => match record_type {
            "comment" | "rating" | "color_tag" => "accepted",
            _ => "forbidden",
        },
        "edit" => "accepted",
        _ => unreachable!(),
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn push_capability_matrix_per_role_and_record_type(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;

    for role in ["view", "comment+rate", "edit"] {
        let member = join_with_role(&owner, project, role, "Bo").await;
        for record_type in RECORD_TYPES {
            let response = push(&member, project, &[change_json(record_type, false)]).await;
            let statuses = push_statuses(response).await;
            assert_eq!(
                statuses[0],
                expected_status(role, record_type),
                "role {role} pushing {record_type}"
            );
        }
        // Photo deletion tombstones are photo changes: view and
        // comment+rate cannot delete photos.
        let response = push(&member, project, &[change_json("photo", true)]).await;
        let statuses = push_statuses(response).await;
        assert_eq!(
            statuses[0],
            if role == "edit" {
                "accepted"
            } else {
                "forbidden"
            },
            "role {role} pushing a photo deletion tombstone"
        );
    }

    // The owner has all rights regardless of role rows.
    let response = push(&owner, project, &[change_json("photo", false)]).await;
    assert_eq!(push_statuses(response).await[0], "accepted");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn mixed_batch_processes_allowed_changes_and_forbids_others(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let member = join_with_role(&owner, project, "comment+rate", "Bo").await;

    let rating = change_json("rating", false);
    let keyword = change_json("keyword", false);
    let comment = change_json("comment", false);
    let rating_id = rating["id"].as_str().unwrap().to_string();
    let keyword_id = keyword["id"].as_str().unwrap().to_string();
    let response = push(&member, project, &[rating, keyword, comment]).await;
    let json = body_json(response).await;
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0]["status"].as_str().unwrap(), "accepted");
    assert_eq!(results[1]["status"].as_str().unwrap(), "forbidden");
    assert_eq!(results[1]["id"].as_str().unwrap(), keyword_id);
    assert_eq!(results[2]["status"].as_str().unwrap(), "accepted");
    assert_eq!(results[0]["id"].as_str().unwrap(), rating_id);

    // Only the accepted changes were stored.
    let response = member
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0"),
            "",
        )
        .await;
    let pulled = body_json(response).await;
    let record_types: Vec<&str> = pulled["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["record_type"].as_str().unwrap())
        .collect();
    assert_eq!(record_types, vec!["rating", "comment"]);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn role_lowered_between_edit_and_push_is_refused_at_push_time(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let member = join_with_role(&owner, project, "edit", "Bo").await;

    // The member could push everything while holding edit.
    let response = push(&member, project, &[change_json("photo", false)]).await;
    assert_eq!(push_statuses(response).await[0], "accepted");

    // The owner lowers the role to view (whole user).
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}/collaborators/{}", member.key_id),
            r#"{"role":"view"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // Offline changes made before the downgrade are refused at push time.
    let response = push(&member, project, &[change_json("photo", false)]).await;
    assert_eq!(push_statuses(response).await[0], "forbidden");
    let response = push(&member, project, &[change_json("comment", false)]).await;
    assert_eq!(push_statuses(response).await[0], "forbidden");

    // Pull still works for a view member.
    let response = member
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn invite_code_role_flows_into_membership_and_responses(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;

    // Invite code with an explicit role; absent role defaults to edit.
    let viewer = join_with_role(&owner, project, "view", "Vi").await;
    let editor = join_with_role(&owner, project, "edit", "Ed").await;
    let response = owner
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/invite-codes"),
            "{}",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let default_code = body_json(response).await["code"]
        .as_str()
        .unwrap()
        .to_string();
    let api_key = generate_api_key();
    let join_body = serde_json::json!({
        "code": default_code, "api_key": api_key, "label": "d", "display_name": "De",
    })
    .to_string();
    let request = axum::http::Request::post("/api/v1/projects/invitations/join")
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(join_body))
        .unwrap();
    let response = owner.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let default_key_id =
        Uuid::parse_str(body_json(response).await["key_id"].as_str().unwrap()).unwrap();
    let default_member = TestClient {
        app: owner.app.clone(),
        api_key,
        key_id: default_key_id,
    };

    // The caller's role is returned with projects.
    for (client, expected) in [
        (&viewer, "view"),
        (&editor, "edit"),
        (&default_member, "edit"),
    ] {
        let response = client.authed("GET", "/api/v1/projects", "").await;
        let projects = body_json(response).await;
        assert_eq!(projects[0]["role"].as_str().unwrap(), expected);
        let response = client
            .authed("GET", &format!("/api/v1/projects/{project}"), "")
            .await;
        // ProjectDetailResponse flattens the project fields.
        assert_eq!(
            body_json(response).await["role"].as_str().unwrap(),
            expected
        );
    }
    let response = owner.authed("GET", "/api/v1/projects", "").await;
    assert_eq!(
        body_json(response).await[0]["role"].as_str().unwrap(),
        "owner"
    );

    // Each member's role is returned with the collaborator list.
    let response = owner
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/collaborators"),
            "",
        )
        .await;
    let collaborators = body_json(response).await;
    let roles: Vec<&str> = collaborators
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, vec!["view", "edit", "edit"]);

    // Invalid role on invite-code creation and on the PATCH: 400.
    let response = owner
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/invite-codes"),
            r#"{"role":"superuser"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}/collaborators/{}", viewer.key_id),
            r#"{"role":"superuser"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // The role PATCH is owner-only: a member gets 404 (no existence leak).
    let response = editor
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}/collaborators/{}", viewer.key_id),
            r#"{"role":"edit"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The owner's own role cannot be changed: 400.
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}/collaborators/{}", owner.key_id),
            r#"{"role":"view"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // The PATCH applies to the whole user: raise the viewer to
    // comment+rate; a rating push is now accepted, a photo push is not.
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}/collaborators/{}", viewer.key_id),
            r#"{"role":"comment+rate"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = push(&viewer, project, &[change_json("rating", false)]).await;
    assert_eq!(push_statuses(response).await[0], "accepted");
    let response = push(&viewer, project, &[change_json("photo", false)]).await;
    assert_eq!(push_statuses(response).await[0], "forbidden");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_request_upload_requires_edit_role(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let viewer = join_with_role(&owner, project, "view", "Vi").await;
    let editor = join_with_role(&owner, project, "edit", "Ed").await;

    // Requesting a file is allowed for every role (view included).
    let body = serde_json::json!({
        "record_id": Uuid::new_v4(),
        "file_kind": "original",
    })
    .to_string();
    let response = viewer
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let request_id = body_json(response).await["id"]
        .as_str()
        .unwrap()
        .to_string();

    // A view member cannot fulfill the request by uploading: 403.
    let response = viewer
        .authed_raw(
            "PUT",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "application/octet-stream",
            b"file-bytes".to_vec(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "forbidden"
    );

    // An edit member can fulfill it.
    let response = editor
        .authed_raw(
            "PUT",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "application/octet-stream",
            b"file-bytes".to_vec(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The requester (view role) can download the file.
    let response = viewer
        .authed(
            "GET",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
}
