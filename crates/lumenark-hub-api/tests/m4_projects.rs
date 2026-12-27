//! End-to-end HTTP tests for M4 slice 2 (design §2): collaborative
//! projects, invite-code invitations, collaborator management, display
//! names, and the membership/ownership authorization rules.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn project_create_list_get_and_validation(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;

    // Defaults: original sync off (OQ-1), propagate_file_deletion off (H8),
    // deprecated cache TTL always null (H8).
    let project = create_project(&client, "Trip").await;
    let response = client
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["name"].as_str().unwrap(), "Trip");
    assert!(!json["original_sync_enabled"].as_bool().unwrap());
    assert!(json["file_cache_ttl_seconds"].is_null());
    assert!(!json["propagate_file_deletion"].as_bool().unwrap());
    assert_eq!(json["collaborators"].as_array().unwrap().len(), 0);

    // The owner lists the project.
    let response = client.authed("GET", "/api/v1/projects", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await.as_array().unwrap().len(), 1);

    // Validation: empty name, over-long name.
    let long_name = format!(r#"{{"name":"{}"}}"#, "x".repeat(201));
    for body in [r#"{"name":""}"#.to_string(), long_name] {
        let response = client.authed("POST", "/api/v1/projects", &body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "body: {body}");
    }

    // H8: the deprecated file_cache_ttl_seconds is still accepted in
    // requests but ignored — any value creates the project and responses
    // always return null for it.
    for ttl in [30, 99999999] {
        let body = format!(r#"{{"name":"P","file_cache_ttl_seconds":{ttl}}}"#);
        let response = client.authed("POST", "/api/v1/projects", &body).await;
        assert_eq!(response.status(), StatusCode::CREATED, "ttl: {ttl}");
        assert!(body_json(response).await["file_cache_ttl_seconds"].is_null());
    }

    // Settings round-trip via PATCH; the deprecated TTL is accepted but
    // ignored (response null), propagate_file_deletion round-trips (H8).
    let response = client
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}"),
            r#"{"original_sync_enabled":true,"file_cache_ttl_seconds":3600,"propagate_file_deletion":true}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["original_sync_enabled"].as_bool().unwrap());
    assert!(json["file_cache_ttl_seconds"].is_null());
    assert!(json["propagate_file_deletion"].as_bool().unwrap());
    assert_eq!(json["name"].as_str().unwrap(), "Trip");

    // PATCH with no fields is rejected.
    let response = client
        .authed("PATCH", &format!("/api/v1/projects/{project}"), "{}")
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn non_members_get_404_everywhere(pool: PgPool) {
    let (client, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&client, "P").await;
    let foreign = foreign_client(&client, &pool).await;

    // Foreign and missing projects are indistinguishable.
    for path in [
        format!("/api/v1/projects/{project}"),
        format!("/api/v1/projects/{}", Uuid::new_v4()),
    ] {
        for method in ["GET", "PATCH", "DELETE"] {
            let response = foreign.authed(method, &path, "{}").await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
        }
    }
    // Member-only GET /collaborators and owner-only POST /invite-codes 404
    // for non-members. (Unregistered method+path pairs answer 405
    // uniformly at the router — no existence leak.)
    let response = foreign
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/collaborators"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = foreign
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/invite-codes"),
            "{}",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = foreign
        .authed(
            "DELETE",
            &format!(
                "/api/v1/projects/{project}/collaborators/{}",
                foreign.key_id
            ),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The foreign user does not see the project in their list.
    let response = foreign.authed("GET", "/api/v1/projects", "").await;
    assert!(body_json(response).await.as_array().unwrap().is_empty());
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn invite_redeem_journey_and_collaborator_management(pool: PgPool) {
    let (client, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&client, "P").await;
    let guest = foreign_client(&client, &pool).await;

    // Display names are set before collaborating so attribution shows them.
    let response = guest
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            r#"{"display_name":"Bo"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["display_name"].as_str().unwrap(),
        "Bo"
    );
    let response = guest
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            &format!(r#"{{"display_name":"{}"}}"#, "x".repeat(101)),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // The owner creates an invite code; the guest redeems it.
    let code = create_invite_code(&client, project).await;
    let response = redeem_invite(&guest, &code).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["project_id"].as_str().unwrap(),
        project.to_string()
    );

    // The code is single-use.
    let response = redeem_invite(&guest, &code).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // An unknown code is rejected.
    let response = redeem_invite(&guest, "AAAAAAAAAAAAAAAAAAAA").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The owner cannot redeem their own project's code.
    let own_code = create_invite_code(&client, project).await;
    let response = redeem_invite(&client, &own_code).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The guest is now a member: sees the project, its detail, and the
    // collaborator list with display name attribution.
    let response = guest.authed("GET", "/api/v1/projects", "").await;
    assert_eq!(body_json(response).await.as_array().unwrap().len(), 1);
    let response = guest
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let collaborators = json["collaborators"].as_array().unwrap();
    assert_eq!(collaborators.len(), 1);
    assert_eq!(collaborators[0]["display_name"].as_str().unwrap(), "Bo");
    assert_eq!(collaborators[0]["key_label"].as_str().unwrap(), "foreign");

    // Members cannot use owner-only endpoints (404, no existence leak).
    let response = guest
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}"),
            r#"{"name":"No"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/invite-codes"),
            "{}",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = guest
        .authed("DELETE", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The owner removes the collaborator: access is lost immediately.
    let response = client
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = guest
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    // H8 (slice 4): a removed member gets 403 membership_ended — the only
    // answer that tells a client its access has ended.
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );
    let response = guest.authed("GET", "/api/v1/projects", "").await;
    assert!(body_json(response).await.as_array().unwrap().is_empty());

    // Removing again 404s; the owner's own keys cannot be removed.
    let response = client
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = client
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", client.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn project_deletion_revokes_access_and_writes_tombstone(pool: PgPool) {
    let (client, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&client, "P").await;
    let guest = foreign_client(&client, &pool).await;
    let code = create_invite_code(&client, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);

    // Owner deletes the project.
    let response = client
        .authed("DELETE", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // Everyone loses access; the project leaves all lists. H8 (slice 4):
    // the owner of the deleted project keeps 404; the former member gets
    // 403 membership_ended.
    let response = client
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = guest
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );
    for c in [&client, &guest] {
        let response = c.authed("GET", "/api/v1/projects", "").await;
        assert!(body_json(response).await.as_array().unwrap().is_empty());
    }

    // A project-level tombstone change record was written, and memberships
    // were revoked: active rows are ended (records kept per
    // desktop-client-support slice 2, H1), none remain active.
    let tombstone: Option<String> = sqlx::query_scalar(
        "SELECT record_type FROM project_changes
         WHERE project_id = $1 AND tombstone AND record_type = 'project'",
    )
    .bind(project)
    .fetch_optional(&pool)
    .await
    .unwrap();
    assert_eq!(tombstone.as_deref(), Some("project"));
    let active_members: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_collaborators
         WHERE project_id = $1 AND ended_at IS NULL",
    )
    .bind(project)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active_members, 0);
    let ended_records: i64 =
        sqlx::query_scalar("SELECT count(*) FROM project_collaborators WHERE project_id = $1")
            .bind(project)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(ended_records >= 1, "ended membership records must be kept");

    // Deleting again 404s (already deleted).
    let response = client
        .authed("DELETE", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
