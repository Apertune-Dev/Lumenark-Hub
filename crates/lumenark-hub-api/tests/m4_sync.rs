//! End-to-end HTTP tests for M4 slice 3 (design §3): change push/pull with
//! sync cursors, idempotent push, field-level conflict detection, baseline
//! snapshots, and attribution snapshots.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Response, StatusCode};
use common::*;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// Build a change record JSON payload.
fn change_json(id: Uuid, record_id: Uuid, field: Option<&str>, revision: i32) -> Value {
    serde_json::json!({
        "id": id,
        "record_id": record_id,
        "record_type": "metadata_field",
        "field": field,
        "revision": revision,
        "client_timestamp": "2026-12-27T10:00:00Z",
        "payload": {"value": "x"}
    })
}

/// Push a batch of changes; returns the raw response.
async fn push(
    client: &TestClient,
    project: Uuid,
    base_cursor: i64,
    changes: &[Value],
) -> Response<Body> {
    let body = serde_json::json!({"base_cursor": base_cursor, "changes": changes}).to_string();
    client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await
}

/// Pull changes since a cursor; returns (status, body).
async fn pull(client: &TestClient, project: Uuid, since: i64) -> (StatusCode, Value) {
    let response = client
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since={since}"),
            "",
        )
        .await;
    let status = response.status();
    (status, body_json(response).await)
}

/// Set up an owner, a collaborating guest (display name "Bo"), and their
/// shared project.
async fn setup_collaboration(pool: &PgPool) -> (TestClient, TestClient, Uuid) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let guest = foreign_client(&owner, pool).await;
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    let response = guest
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            r#"{"display_name":"Bo"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    (owner, guest, project)
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn push_pull_roundtrip_between_collaborators(pool: PgPool) {
    let (owner, guest, project) = setup_collaboration(&pool).await;
    let response = owner
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            r#"{"display_name":"Ann"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // Owner pushes two changes.
    let record = Uuid::new_v4();
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1);
    let c2 = change_json(Uuid::new_v4(), record, Some("rating"), 1);
    let response = push(&owner, project, 0, &[c1, c2]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");
    assert_eq!(json["results"][1]["status"].as_str().unwrap(), "accepted");
    let seq1 = json["results"][0]["seq"].as_i64().unwrap();
    let seq2 = json["results"][1]["seq"].as_i64().unwrap();
    assert!(seq1 < seq2);
    assert_eq!(json["cursor"].as_i64().unwrap(), seq2);

    // Guest pulls from 0: both changes, with owner attribution.
    let (status, json) = pull(&guest, project, 0).await;
    assert_eq!(status, StatusCode::OK);
    let changes = json["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["seq"].as_i64().unwrap(), seq1);
    assert_eq!(
        changes[0]["author_key_id"].as_str().unwrap(),
        owner.key_id.to_string()
    );
    assert_eq!(changes[0]["author_display_name"].as_str().unwrap(), "Ann");
    assert_eq!(changes[0]["field"].as_str().unwrap(), "caption");
    assert_eq!(json["cursor"].as_i64().unwrap(), seq2);
    assert!(json["pending_file_requests"].as_array().unwrap().is_empty());

    // Guest pushes a change based on that cursor; owner pulls it.
    let c3 = change_json(Uuid::new_v4(), record, Some("keywords"), 1);
    let response = push(&guest, project, seq2, &[c3]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");
    let seq3 = json["results"][0]["seq"].as_i64().unwrap();

    let (status, json) = pull(&owner, project, seq2).await;
    assert_eq!(status, StatusCode::OK);
    let changes = json["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["seq"].as_i64().unwrap(), seq3);
    assert_eq!(
        changes[0]["author_key_id"].as_str().unwrap(),
        guest.key_id.to_string()
    );
    assert_eq!(changes[0]["author_display_name"].as_str().unwrap(), "Bo");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn push_is_idempotent_on_retry(pool: PgPool) {
    let (owner, _guest, project) = setup_collaboration(&pool).await;
    let c1 = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);

    let response = push(&owner, project, 0, std::slice::from_ref(&c1)).await;
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");

    // Retry after a lost response: dedup, no second copy.
    let response = push(&owner, project, 0, &[c1]).await;
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "duplicate");

    let (_status, json) = pull(&owner, project, 0).await;
    assert_eq!(json["changes"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn conflict_same_field_vs_merge_different_fields(pool: PgPool) {
    let (owner, guest, project) = setup_collaboration(&pool).await;
    let record = Uuid::new_v4();

    // Owner pushes (record, caption) rev 1.
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1);
    let response = push(&owner, project, 0, &[c1]).await;
    let json = body_json(response).await;
    let seq1 = json["results"][0]["seq"].as_i64().unwrap();

    // Guest (stale cursor 0) pushes the same field: conflict, not stored.
    let c2 = change_json(Uuid::new_v4(), record, Some("caption"), 2);
    let response = push(&guest, project, 0, std::slice::from_ref(&c2)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "conflict");
    assert_eq!(json["results"][0]["server_seq"].as_i64().unwrap(), seq1);
    assert_eq!(json["results"][0]["server_revision"].as_i64().unwrap(), 1);
    assert_eq!(
        json["results"][0]["server_author_key_id"].as_str().unwrap(),
        owner.key_id.to_string()
    );
    let (_status, json) = pull(&guest, project, 0).await;
    assert_eq!(json["changes"].as_array().unwrap().len(), 1);

    // With an up-to-date cursor the same change is accepted.
    let response = push(&guest, project, seq1, &[c2]).await;
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");

    // Different field of the same record merges without conflict.
    let c3 = change_json(Uuid::new_v4(), record, Some("rating"), 1);
    let response = push(&guest, project, 0, &[c3]).await;
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");

    // Different record, same field name: also merges.
    let c4 = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);
    let response = push(&guest, project, 0, &[c4]).await;
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");

    // Two changes to the same field within ONE batch never conflict with
    // each other (phase-1 checks run against the pre-push state).
    let c5 = change_json(Uuid::new_v4(), record, Some("keywords"), 1);
    let c6 = change_json(Uuid::new_v4(), record, Some("keywords"), 2);
    let response = push(&owner, project, 0, &[c5, c6]).await;
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");
    assert_eq!(json["results"][1]["status"].as_str().unwrap(), "accepted");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn pull_pagination_and_interrupted_resume(pool: PgPool) {
    let (owner, _guest, project) = setup_collaboration(&pool).await;
    let record = Uuid::new_v4();
    let changes: Vec<Value> = (0..3)
        .map(|i| change_json(Uuid::new_v4(), record, Some("caption"), i + 1))
        .collect();
    let response = push(&owner, project, 0, &changes).await;
    let json = body_json(response).await;
    let seq3 = json["cursor"].as_i64().unwrap();

    // First page: limit 2.
    let response = owner
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0&limit=2"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["changes"].as_array().unwrap().len(), 2);
    let cursor = json["cursor"].as_i64().unwrap();
    assert!(cursor < seq3);

    // Resume from the cursor: the remaining change arrives.
    let (_status, json) = pull(&owner, project, cursor).await;
    assert_eq!(json["changes"].as_array().unwrap().len(), 1);
    assert_eq!(json["cursor"].as_i64().unwrap(), seq3);

    // Nothing newer: empty page, cursor unchanged.
    let (_status, json) = pull(&owner, project, seq3).await;
    assert!(json["changes"].as_array().unwrap().is_empty());
    assert_eq!(json["cursor"].as_i64().unwrap(), seq3);

    // Invalid query parameters.
    for uri in [
        format!("/api/v1/projects/{project}/changes?since=-1"),
        format!("/api/v1/projects/{project}/changes?limit=0"),
        format!("/api/v1/projects/{project}/changes?limit=1001"),
    ] {
        let response = owner.authed("GET", &uri, "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn baseline_snapshot_returns_full_log(pool: PgPool) {
    let (owner, guest, project) = setup_collaboration(&pool).await;
    let record = Uuid::new_v4();

    // Empty project: empty log, cursor 0.
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{project}/snapshot"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["changes"].as_array().unwrap().is_empty());
    assert_eq!(json["cursor"].as_i64().unwrap(), 0);

    // Both collaborators push; the snapshot returns the complete log.
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1);
    let c2 = change_json(Uuid::new_v4(), record, Some("rating"), 1);
    assert_eq!(
        push(&owner, project, 0, &[c1]).await.status(),
        StatusCode::OK
    );
    let response = push(&guest, project, 0, &[c2]).await;
    let json = body_json(response).await;
    let cursor = json["cursor"].as_i64().unwrap();

    let response = guest
        .authed("GET", &format!("/api/v1/projects/{project}/snapshot"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["changes"].as_array().unwrap().len(), 2);
    assert_eq!(json["cursor"].as_i64().unwrap(), cursor);

    // Non-members cannot snapshot (404, no existence leak).
    let foreign = foreign_client(&owner, &pool).await;
    let response = foreign
        .authed("GET", &format!("/api/v1/projects/{project}/snapshot"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn removed_collaborator_and_foreign_sync_rejected(pool: PgPool) {
    let (owner, guest, project) = setup_collaboration(&pool).await;
    let c1 = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);

    // A foreign (never-member) key cannot push or pull.
    let foreign = foreign_client(&owner, &pool).await;
    assert_eq!(
        push(&foreign, project, 0, std::slice::from_ref(&c1))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let (status, _json) = pull(&foreign, project, 0).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The collaborator can push, then is removed: access is gone immediately.
    assert_eq!(
        push(&guest, project, 0, &[c1]).await.status(),
        StatusCode::OK
    );
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let c2 = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("rating"), 1);
    // H8 (slice 4): the removed collaborator gets 403 membership_ended.
    let response = push(&guest, project, 0, &[c2]).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );
    let (status, json) = pull(&guest, project, 0).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(json["error"]["code"].as_str().unwrap(), "membership_ended");

    // The removed collaborator's earlier change remains, attributed.
    let (_status, json) = pull(&owner, project, 0).await;
    let changes = json["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0]["author_key_id"].as_str().unwrap(),
        guest.key_id.to_string()
    );
    assert_eq!(changes[0]["author_display_name"].as_str().unwrap(), "Bo");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn push_validation_and_per_change_results(pool: PgPool) {
    let (owner, _guest, project) = setup_collaboration(&pool).await;

    // Empty batch and negative cursor are request-level errors.
    let response = push(&owner, project, 0, &[]).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let c1 = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);
    let response = push(&owner, project, -1, &[c1]).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Over-size batch.
    let many: Vec<Value> = (0..501)
        .map(|_| change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1))
        .collect();
    let response = push(&owner, project, 0, &many).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Per-change validation: invalid changes are reported, valid ones in
    // the same batch still land.
    let mut bad_type = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);
    bad_type["record_type"] = Value::String("bogus".to_string());
    let mut bad_revision = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);
    bad_revision["revision"] = Value::from(0);
    let good = change_json(Uuid::new_v4(), Uuid::new_v4(), Some("caption"), 1);
    let response = push(&owner, project, 0, &[bad_type, bad_revision, good]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "invalid");
    assert!(
        json["results"][0]["message"]
            .as_str()
            .unwrap()
            .contains("record_type")
    );
    assert_eq!(json["results"][1]["status"].as_str().unwrap(), "invalid");
    assert_eq!(json["results"][2]["status"].as_str().unwrap(), "accepted");

    let (_status, json) = pull(&owner, project, 0).await;
    assert_eq!(json["changes"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn attribution_display_name_is_a_write_time_snapshot(pool: PgPool) {
    let (owner, _guest, project) = setup_collaboration(&pool).await;
    let record = Uuid::new_v4();

    let response = owner
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            r#"{"display_name":"Ann"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1);
    assert_eq!(
        push(&owner, project, 0, &[c1]).await.status(),
        StatusCode::OK
    );

    // Renaming does not rewrite history: the first record keeps "Ann".
    let response = owner
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            r#"{"display_name":"Annie"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let c2 = change_json(Uuid::new_v4(), record, Some("rating"), 1);
    assert_eq!(
        push(&owner, project, 0, &[c2]).await.status(),
        StatusCode::OK
    );

    let (_status, json) = pull(&owner, project, 0).await;
    let changes = json["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["author_display_name"].as_str().unwrap(), "Ann");
    assert_eq!(changes[1]["author_display_name"].as_str().unwrap(), "Annie");
}
