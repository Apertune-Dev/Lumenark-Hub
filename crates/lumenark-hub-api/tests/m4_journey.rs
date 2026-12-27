//! M4 journey test (tasks.md slice 5): one end-to-end collaboration
//! scenario tying together projects, invitations, bidirectional sync with
//! cursors, conflict detection, the file-request lifecycle, collaborator
//! removal, and project deletion.
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Response, StatusCode};
use common::*;
use lumenark_hub_storage::RenditionStore;
use serde_json::Value;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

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

async fn push(client: &TestClient, project: Uuid, base_cursor: i64, changes: &[Value]) -> Value {
    let body = serde_json::json!({"base_cursor": base_cursor, "changes": changes}).to_string();
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await
}

async fn pull(client: &TestClient, project: Uuid, since: i64) -> Value {
    let response = client
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since={since}"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await
}

async fn body_bytes(response: Response<Body>) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn m4_collaboration_journey(pool: PgPool) {
    // --- Project creation with settings + display names ---------------
    let (owner, _code, store) = TestClient::with_shared_store(pool.clone()).await;
    let body = r#"{"name":"Alps Trip","original_sync_enabled":true,"file_cache_ttl_seconds":3600}"#;
    let response = owner.authed("POST", "/api/v1/projects", body).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let project = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();
    for (client, name) in [(&owner, "Ann")] {
        let response = client
            .authed(
                "PATCH",
                "/api/v1/identity/display-name",
                &format!(r#"{{"display_name":"{name}"}}"#),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    // --- Invitation -----------------------------------------------------
    let guest = foreign_client(&owner, &pool).await;
    let code = create_invite_code(&owner, project).await;
    let response = redeem_invite(&guest, &code).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = guest
        .authed(
            "PATCH",
            "/api/v1/identity/display-name",
            r#"{"display_name":"Bo"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // Guest's first sync: baseline snapshot (empty log, cursor 0).
    let response = guest
        .authed("GET", &format!("/api/v1/projects/{project}/snapshot"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot = body_json(response).await;
    assert!(snapshot["changes"].as_array().unwrap().is_empty());
    let mut guest_cursor = snapshot["cursor"].as_i64().unwrap();
    assert_eq!(guest_cursor, 0);

    // --- Bidirectional sync ---------------------------------------------
    let record = Uuid::new_v4();
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1);
    let c2 = change_json(Uuid::new_v4(), record, Some("rating"), 1);
    let pushed = push(&owner, project, 0, &[c1, c2]).await;
    let owner_cursor = pushed["cursor"].as_i64().unwrap();

    // Guest pulls incrementally from their cursor.
    let pulled = pull(&guest, project, guest_cursor).await;
    assert_eq!(pulled["changes"].as_array().unwrap().len(), 2);
    assert_eq!(
        pulled["changes"][0]["author_display_name"]
            .as_str()
            .unwrap(),
        "Ann"
    );
    guest_cursor = pulled["cursor"].as_i64().unwrap();
    assert_eq!(guest_cursor, owner_cursor);

    // Guest pushes back; owner pulls.
    let c3 = change_json(Uuid::new_v4(), record, Some("keywords"), 1);
    let pushed = push(&guest, project, guest_cursor, &[c3]).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "accepted");
    let pulled = pull(&owner, project, owner_cursor).await;
    assert_eq!(pulled["changes"].as_array().unwrap().len(), 1);
    assert_eq!(
        pulled["changes"][0]["author_display_name"]
            .as_str()
            .unwrap(),
        "Bo"
    );
    let owner_cursor = pulled["cursor"].as_i64().unwrap();

    // --- Conflict detection ------------------------------------------------
    // Guest pushes a stale same-field change (base_cursor 0): conflict.
    let stale = change_json(Uuid::new_v4(), record, Some("caption"), 2);
    let pushed = push(&guest, project, 0, &[stale]).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "conflict");
    // A different field with the same stale cursor merges cleanly.
    let other_field = change_json(Uuid::new_v4(), record, Some("color_label"), 1);
    let pushed = push(&guest, project, 0, &[other_field]).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "accepted");
    guest_cursor = pushed["cursor"].as_i64().unwrap();

    // --- File request lifecycle --------------------------------------------
    let file_record = Uuid::new_v4();
    let body = format!(r#"{{"record_id":"{file_record}"}}"#);
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let request_id = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();

    // Owner's next pull surfaces the pending request.
    let pulled = pull(&owner, project, owner_cursor).await;
    let pending = pulled["pending_file_requests"].as_array().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["id"].as_str().unwrap(), request_id.to_string());

    // Owner (holder) uploads; guest downloads; relay copy deleted.
    let file_bytes = b"journey-file-bytes";
    let response = owner
        .authed_raw(
            "PUT",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "application/octet-stream",
            file_bytes.to_vec(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let relay = lumenark_hub_storage::relay_key(request_id);
    assert!(store.exists(&relay).await.unwrap());

    let response = guest
        .authed(
            "GET",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_bytes(response).await, file_bytes.to_vec());
    assert!(!store.exists(&relay).await.unwrap());

    // --- Collaborator removal ------------------------------------------------
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // Guest loses access immediately; their synced changes remain attributed.
    // H8 (slice 4): the removed member gets 403 membership_ended.
    let c4 = change_json(Uuid::new_v4(), record, Some("caption"), 3);
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &serde_json::json!({"base_cursor": guest_cursor, "changes": [c4]}).to_string(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(response).await["error"]["code"].as_str().unwrap(),
        "membership_ended"
    );
    let pulled = pull(&owner, project, 0).await;
    let authors: Vec<&str> = pulled["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["author_display_name"].as_str().unwrap())
        .collect();
    assert!(
        authors.contains(&"Bo"),
        "guest attribution preserved: {authors:?}"
    );

    // --- Project deletion ------------------------------------------------------
    let response = owner
        .authed("DELETE", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{project}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The deletion tombstone is in the log for any future sync client.
    let tombstone: Option<bool> = sqlx::query_scalar(
        "SELECT tombstone FROM project_changes
         WHERE project_id = $1 AND record_type = 'project'",
    )
    .bind(project)
    .fetch_optional(&pool)
    .await
    .unwrap();
    assert_eq!(tombstone, Some(true));

    // Relay store holds no orphaned bytes from the journey.
    let dyn_store: Arc<dyn RenditionStore> = store;
    assert!(!dyn_store.exists(&relay).await.unwrap());
}
