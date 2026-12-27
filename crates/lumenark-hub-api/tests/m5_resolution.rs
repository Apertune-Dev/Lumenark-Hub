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
