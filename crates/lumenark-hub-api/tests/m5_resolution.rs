//! End-to-end HTTP tests for M5 slice 1 (design §2, §4): the overwrite
//! resolution marker on push, resolution change records, and conflict
//! audit logging (detections + resolutions).
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Response, StatusCode};
use common::*;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

fn change_json(
    id: Uuid,
    record_id: Uuid,
    field: Option<&str>,
    revision: i32,
    resolution: Option<&str>,
) -> Value {
    let mut v = serde_json::json!({
        "id": id,
        "record_id": record_id,
        "record_type": "metadata_field",
        "field": field,
        "revision": revision,
        "client_timestamp": "2026-12-27T10:00:00Z",
        "payload": {"value": "x"}
    });
    if let Some(r) = resolution {
        v["resolution"] = Value::String(r.to_string());
    }
    v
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

async fn push_raw(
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

/// Conflict audit rows for a project, oldest first: (action, details).
async fn conflict_audit(pool: &PgPool, project: Uuid) -> Vec<(String, Value)> {
    sqlx::query_as::<_, (String, Option<Value>)>(
        "SELECT action, details FROM audit_log
         WHERE action LIKE 'conflict.%' AND details->>'project_id' = $1
         ORDER BY id",
    )
    .bind(project.to_string())
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|(action, details)| (action, details.unwrap_or(Value::Null)))
    .collect()
}

/// Set up an owner (display name "Ann"), a collaborating guest ("Bo"),
/// and their shared project.
async fn setup(pool: &PgPool) -> (TestClient, TestClient, Uuid) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let guest = foreign_client(&owner, pool).await;
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    for (client, name) in [(&owner, "Ann"), (&guest, "Bo")] {
        let response = client
            .authed(
                "PATCH",
                "/api/v1/identity/display-name",
                &format!(r#"{{"display_name":"{name}"}}"#),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    (owner, guest, project)
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn overwrite_marker_resolves_conflict_and_propagates(pool: PgPool) {
    let (owner, guest, project) = setup(&pool).await;
    let record = Uuid::new_v4();

    // Owner pushes (record, caption) rev 1.
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1, None);
    let pushed = push(&owner, project, 0, &[c1]).await;
    let seq1 = pushed["results"][0]["seq"].as_i64().unwrap();

    // Guest pushes the same field with a stale cursor, no marker: conflict,
    // and the detection is audit-logged.
    let c2_id = Uuid::new_v4();
    let c2 = change_json(c2_id, record, Some("caption"), 2, None);
    let pushed = push(&guest, project, 0, &[c2]).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "conflict");
    let audit = conflict_audit(&pool, project).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].0, "conflict.detected");
    assert_eq!(
        audit[0].1["rejected_change_id"].as_str().unwrap(),
        c2_id.to_string()
    );
    assert_eq!(audit[0].1["server_seq"].as_i64().unwrap(), seq1);
    assert_eq!(audit[0].1["reporter_display_name"].as_str().unwrap(), "Bo");

    // Guest re-pushes the SAME change with the overwrite marker: stored as
    // a resolution change record.
    let c2_marked = change_json(c2_id, record, Some("caption"), 2, Some("overwrite"));
    let pushed = push(&guest, project, 0, std::slice::from_ref(&c2_marked)).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "accepted");
    let seq2 = pushed["results"][0]["seq"].as_i64().unwrap();

    // The resolution audit entry records the outcome + superseded server info.
    let audit = conflict_audit(&pool, project).await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[1].0, "conflict.resolve");
    assert_eq!(audit[1].1["outcome"].as_str().unwrap(), "overwrite");
    assert_eq!(audit[1].1["superseded_server_seq"].as_i64().unwrap(), seq1);
    assert_eq!(
        audit[1].1["resolved_change_id"].as_str().unwrap(),
        c2_id.to_string()
    );
    assert_eq!(audit[1].1["resolved_seq"].as_i64().unwrap(), seq2);
    assert_eq!(audit[1].1["resolver_display_name"].as_str().unwrap(), "Bo");

    // Pull shows the resolution marker on the stored change.
    let pulled = pull(&guest, project, 0).await;
    let changes = pulled["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes[0]["resolution"].is_null());
    assert_eq!(changes[1]["resolution"].as_str().unwrap(), "overwrite");
    assert_eq!(changes[1]["author_display_name"].as_str().unwrap(), "Bo");

    // Propagation: the owner pulls the resolution with its marker.
    let pulled = pull(&owner, project, seq1).await;
    let changes = pulled["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["resolution"].as_str().unwrap(), "overwrite");
    assert_eq!(changes[0]["seq"].as_i64().unwrap(), seq2);

    // Retrying the resolution push dedups.
    let pushed = push(&guest, project, 0, &[c2_marked]).await;
    assert_eq!(
        pushed["results"][0]["status"].as_str().unwrap(),
        "duplicate"
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn marker_without_conflict_stores_normally(pool: PgPool) {
    let (owner, _guest, project) = setup(&pool).await;
    let record = Uuid::new_v4();

    // Marker present but no conflict exists: normal store, no resolution
    // column set, no resolution audit (approved open point 4).
    let c1 = change_json(
        Uuid::new_v4(),
        record,
        Some("caption"),
        1,
        Some("overwrite"),
    );
    let pushed = push(&owner, project, 0, &[c1]).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "accepted");

    let pulled = pull(&owner, project, 0).await;
    let changes = pulled["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert!(changes[0]["resolution"].is_null());

    let audit = conflict_audit(&pool, project).await;
    assert!(audit.is_empty(), "no conflict audit expected: {audit:?}");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn invalid_marker_is_rejected_per_change(pool: PgPool) {
    let (owner, _guest, project) = setup(&pool).await;
    let record = Uuid::new_v4();

    let bad = change_json(Uuid::new_v4(), record, Some("caption"), 1, Some("force"));
    let good = change_json(Uuid::new_v4(), record, Some("rating"), 1, None);
    let response = push_raw(&owner, project, 0, &[bad, good]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "invalid");
    assert!(
        json["results"][0]["message"]
            .as_str()
            .unwrap()
            .contains("resolution")
    );
    assert_eq!(json["results"][1]["status"].as_str().unwrap(), "accepted");

    // Only the valid change was stored.
    let pulled = pull(&owner, project, 0).await;
    assert_eq!(pulled["changes"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn outcome_reports_are_audited_without_change_records(pool: PgPool) {
    let (owner, guest, project) = setup(&pool).await;
    let record = Uuid::new_v4();

    // Create a real conflict first (detection audit entry).
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1, None);
    push(&owner, project, 0, &[c1]).await;
    let c2 = change_json(Uuid::new_v4(), record, Some("caption"), 2, None);
    let pushed = push(&guest, project, 0, &[c2]).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "conflict");

    // Report "load from server" with a base cursor for context.
    let body = serde_json::json!({
        "record_id": record,
        "field": "caption",
        "outcome": "load_from_server",
        "base_cursor": 0
    });
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/resolutions"),
            &body.to_string(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // Report "stay out of sync" at record level (no field).
    let body = serde_json::json!({
        "record_id": record,
        "outcome": "stay_out_of_sync"
    });
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/resolutions"),
            &body.to_string(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // Audit: one detection + two resolves with outcomes and attribution.
    let audit = conflict_audit(&pool, project).await;
    assert_eq!(audit.len(), 3);
    assert_eq!(audit[0].0, "conflict.detected");
    assert_eq!(audit[1].0, "conflict.resolve");
    assert_eq!(audit[1].1["outcome"].as_str().unwrap(), "load_from_server");
    assert_eq!(audit[1].1["base_cursor"].as_i64().unwrap(), 0);
    assert_eq!(audit[1].1["resolver_display_name"].as_str().unwrap(), "Bo");
    assert_eq!(audit[1].1["field"].as_str().unwrap(), "caption");
    assert_eq!(audit[2].0, "conflict.resolve");
    assert_eq!(audit[2].1["outcome"].as_str().unwrap(), "stay_out_of_sync");
    assert!(audit[2].1["field"].is_null());

    // Reports create no change records: the log still holds only the
    // owner's original change.
    let pulled = pull(&guest, project, 0).await;
    assert_eq!(pulled["changes"].as_array().unwrap().len(), 1);
}

/// POST a resolution report; returns the status code.
async fn post_report(client: &TestClient, url: &str, body: Value) -> StatusCode {
    client.authed("POST", url, &body.to_string()).await.status()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn report_endpoint_validation_and_authorization(pool: PgPool) {
    let (owner, guest, project) = setup(&pool).await;
    let foreign = foreign_client(&owner, &pool).await;
    let record = Uuid::new_v4();
    let url = format!("/api/v1/projects/{project}/resolutions");

    // "overwrite" is rejected here — it goes through the push marker.
    let body = serde_json::json!({"record_id": record, "outcome": "overwrite"});
    assert_eq!(
        post_report(&guest, &url, body).await,
        StatusCode::BAD_REQUEST
    );
    // Unknown outcome.
    let body = serde_json::json!({"record_id": record, "outcome": "bogus"});
    assert_eq!(
        post_report(&guest, &url, body).await,
        StatusCode::BAD_REQUEST
    );
    // Field too long.
    let body = serde_json::json!({
        "record_id": record,
        "field": "x".repeat(201),
        "outcome": "load_from_server"
    });
    assert_eq!(
        post_report(&guest, &url, body).await,
        StatusCode::BAD_REQUEST
    );
    // Negative base cursor.
    let body = serde_json::json!({
        "record_id": record,
        "outcome": "stay_out_of_sync",
        "base_cursor": -1
    });
    assert_eq!(
        post_report(&guest, &url, body).await,
        StatusCode::BAD_REQUEST
    );
    // Non-member: 404 (no existence leak).
    let body = serde_json::json!({"record_id": record, "outcome": "load_from_server"});
    assert_eq!(
        post_report(&foreign, &url, body.clone()).await,
        StatusCode::NOT_FOUND
    );
    // Missing project: 404.
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{}/resolutions", Uuid::new_v4()),
            &body.to_string(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // Nothing was audited by the rejected reports.
    assert!(conflict_audit(&pool, project).await.is_empty());
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn project_audit_view_lists_conflicts_for_members(pool: PgPool) {
    let (owner, guest, project) = setup(&pool).await;
    let foreign = foreign_client(&owner, &pool).await;
    let record = Uuid::new_v4();

    // Detection + overwrite resolution (slice-1 flow).
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1, None);
    push(&owner, project, 0, &[c1]).await;
    let c2_id = Uuid::new_v4();
    let c2 = change_json(c2_id, record, Some("caption"), 2, None);
    push(&guest, project, 0, &[c2]).await;
    let c2_marked = change_json(c2_id, record, Some("caption"), 2, Some("overwrite"));
    push(&guest, project, 0, std::slice::from_ref(&c2_marked)).await;

    // Members see the project's audit entries, newest first, with details.
    let response = guest
        .authed("GET", &format!("/api/v1/projects/{project}/audit"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let rows = body_json(response).await;
    let entries = rows.as_array().unwrap();
    let actions: Vec<&str> = entries
        .iter()
        .map(|r| r["action"].as_str().unwrap())
        .collect();
    assert!(actions.contains(&"conflict.detected"), "{actions:?}");
    assert!(actions.contains(&"conflict.resolve"), "{actions:?}");
    assert!(actions.contains(&"project.create"), "{actions:?}");
    // Newest first: the resolve entry precedes the detection.
    let resolve_pos = actions
        .iter()
        .position(|a| *a == "conflict.resolve")
        .unwrap();
    let detect_pos = actions
        .iter()
        .position(|a| *a == "conflict.detected")
        .unwrap();
    assert!(resolve_pos < detect_pos);
    // Details are included in the view.
    let resolve_row = entries
        .iter()
        .find(|r| r["action"].as_str().unwrap() == "conflict.resolve")
        .unwrap();
    assert_eq!(
        resolve_row["details"]["outcome"].as_str().unwrap(),
        "overwrite"
    );

    // Non-members get 404.
    let response = foreign
        .authed("GET", &format!("/api/v1/projects/{project}/audit"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // Another project's view does not include this project's conflicts.
    let other = create_project(&owner, "Q").await;
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{other}/audit"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let rows = body_json(response).await;
    let actions: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["action"].as_str().unwrap())
        .collect();
    assert!(!actions.contains(&"conflict.detected"), "{actions:?}");
    assert!(!actions.contains(&"conflict.resolve"), "{actions:?}");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn m5_resolution_journey(pool: PgPool) {
    // One end-to-end resolution story: conflict → user chooses overwrite
    // → marked re-push → winning version propagates with its marker →
    // the project audit view tells the story; a deferred change
    // re-presents as a conflict on the next push (stateless,
    // OQ-11/OQ-13).
    let (owner, guest, project) = setup(&pool).await;
    let foreign = foreign_client(&owner, &pool).await;
    let record = Uuid::new_v4();

    // Owner and guest both edit the same field offline.
    let c1 = change_json(Uuid::new_v4(), record, Some("caption"), 1, None);
    let pushed = push(&owner, project, 0, &[c1]).await;
    let seq1 = pushed["cursor"].as_i64().unwrap();
    let c2_id = Uuid::new_v4();
    let c2 = change_json(c2_id, record, Some("caption"), 2, None);
    let pushed = push(&guest, project, 0, std::slice::from_ref(&c2)).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "conflict");

    // The guest defers first ("stay out of sync"): reported for audit,
    // and the deferred change still conflicts when re-pushed without a
    // marker (re-presentation via stateless recomputation).
    let body = serde_json::json!({
        "record_id": record,
        "field": "caption",
        "outcome": "stay_out_of_sync"
    });
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/resolutions"),
            &body.to_string(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let pushed = push(&guest, project, 0, std::slice::from_ref(&c2)).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "conflict");

    // The guest then chooses "overwrite server": marked re-push stores
    // the winning version as a resolution change record.
    let c2_marked = change_json(c2_id, record, Some("caption"), 2, Some("overwrite"));
    let pushed = push(&guest, project, 0, std::slice::from_ref(&c2_marked)).await;
    assert_eq!(pushed["results"][0]["status"].as_str().unwrap(), "accepted");

    // The owner (and any future client) pulls the winning version with
    // its resolution marker.
    let pulled = pull(&owner, project, seq1).await;
    let changes = pulled["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["resolution"].as_str().unwrap(), "overwrite");
    assert_eq!(changes[0]["author_display_name"].as_str().unwrap(), "Bo");

    // A third client's baseline snapshot includes the resolution marker.
    let code = create_invite_code(&owner, project).await;
    assert_eq!(
        redeem_invite(&foreign, &code).await.status(),
        StatusCode::OK
    );
    let response = foreign
        .authed("GET", &format!("/api/v1/projects/{project}/snapshot"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot = body_json(response).await;
    let changes = snapshot["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[1]["resolution"].as_str().unwrap(), "overwrite");

    // The project audit view tells the whole story, newest first:
    // resolve (overwrite) → detect (deferred re-push) → resolve
    // (stay_out_of_sync) → detect (original conflict).
    let response = owner
        .authed("GET", &format!("/api/v1/projects/{project}/audit"), "")
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let rows = body_json(response).await;
    let conflict_actions: Vec<(&str, &str)> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["action"].as_str().unwrap().starts_with("conflict."))
        .map(|r| {
            (
                r["action"].as_str().unwrap(),
                r["details"]["outcome"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        conflict_actions,
        vec![
            ("conflict.resolve", "overwrite"),
            ("conflict.detected", ""),
            ("conflict.resolve", "stay_out_of_sync"),
            ("conflict.detected", ""),
        ]
    );
}
