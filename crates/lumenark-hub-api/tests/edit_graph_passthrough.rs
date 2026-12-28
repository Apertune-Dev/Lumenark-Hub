//! End-to-end HTTP regression tests for Lumenark client edit-graph
//! version 23 (dodge and burn brush strokes). The Hub needs no feature
//! for it and must keep treating `edit_graph` payloads as opaque JSON:
//! no validation, no removal of unknown keys, no changed values, and no
//! check of the version inside the payload; pulls return the same JSON
//! content that was pushed; the push limits stay 32 MiB per request
//! (`HUB_MAX_PUSH_BYTES`) and 500 changes per batch with no smaller
//! per-change limit; and view / comment+rate members still cannot push
//! `edit_graph` changes (sync spec: Push Size Limit, Role-Checked
//! Pushes; collaboration spec: Member Roles; docs/api.md: opaque
//! `payload` JSON).
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Build an edit-graph v23 payload as the Lumenark client sends it: the
/// whole edit graph with `"version": 23`, a dodge brush stroke carrying
/// the new `"builds_up": true` boolean, a burn stroke that omits it
/// (left out when false), an unknown key the Hub does not know, and
/// about `target_bytes` of stroke points. Point coordinates use exact
/// binary fractions so the JSONB round-trip preserves them exactly (no
/// exponent notation, no trailing-zero normalization).
fn edit_graph_v23_payload(target_bytes: usize) -> Value {
    // ~15 bytes per point as `[x,y]`; grow the point count until the
    // serialized payload reaches the target size.
    let mut count = target_bytes / 15;
    loop {
        let points: Vec<[f64; 2]> = (0..count)
            .map(|i| [(i % 2000) as f64 + 0.5, (i % 1000) as f64 + 0.25])
            .collect();
        let payload = json!({
            "version": 23,
            "tool": "dodge-and-burn",
            "strokes": [
                {
                    "brush": "soft-round",
                    "mode": "dodge",
                    "builds_up": true,
                    "points": points,
                },
                {
                    "brush": "soft-round",
                    "mode": "burn",
                    "opacity": 0.5,
                    "points": [[1.5, 2.25], [3.5, 4.75]],
                },
            ],
            "future_client_key": {"nested": [1, 2, 3], "unknown": "kept as-is"},
        });
        let size = serde_json::to_string(&payload).unwrap().len();
        if size >= target_bytes {
            return payload;
        }
        count += (target_bytes - size) / 15 + 1;
    }
}

/// Build one change record as the client sends it: record_type
/// `edit_graph`, field `edits`, the whole edit graph as the payload.
fn edit_graph_change(payload: Value) -> Value {
    json!({
        "id": Uuid::new_v4(),
        "record_id": Uuid::new_v4(),
        "record_type": "edit_graph",
        "field": "edits",
        "revision": 1,
        "client_timestamp": "2026-12-27T10:00:00Z",
        "payload": payload,
    })
}

/// Push a batch; returns the raw response.
async fn push(client: &TestClient, project: Uuid, changes: &[Value]) -> axum::response::Response {
    let body = json!({"base_cursor": 0, "changes": changes}).to_string();
    client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn edit_graph_v23_payload_roundtrips_unchanged(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool).await;
    let project = create_project(&owner, "P").await;
    let editor = join_with_role(&owner, project, "edit", "Ed").await;
    let viewer = join_with_role(&owner, project, "view", "Vi").await;

    // About 5 MiB of stroke points, well under the default 32 MiB push
    // cap (HUB_MAX_PUSH_BYTES) and far above axum's 2 MiB default: a
    // single large change must be accepted (no smaller per-change limit).
    let payload = edit_graph_v23_payload(5 * 1024 * 1024);
    let size = serde_json::to_string(&payload).unwrap().len();
    assert!(
        (5 * 1024 * 1024..6 * 1024 * 1024).contains(&size),
        "test payload must be ~5 MiB, got {size}"
    );

    let change = edit_graph_change(payload.clone());
    let change_id = change["id"].as_str().unwrap().to_string();
    let response = push(&editor, project, &[change]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");

    // Another member pulls the change (pull is allowed for every role):
    // the payload must come back with the same JSON content that was
    // pushed — version 23, builds_up, the unknown key, and every point.
    let response = viewer
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let pulled = body_json(response).await;
    let changes = pulled["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    let record = &changes[0];
    assert_eq!(record["id"].as_str().unwrap(), change_id);
    assert_eq!(record["record_type"].as_str().unwrap(), "edit_graph");
    assert_eq!(record["field"].as_str().unwrap(), "edits");
    assert_eq!(record["payload"], payload);

    // Sentinel checks, so a failure names exactly what was lost.
    assert_eq!(record["payload"]["version"], json!(23));
    assert_eq!(record["payload"]["strokes"][0]["builds_up"], json!(true));
    assert_eq!(
        record["payload"]["future_client_key"],
        payload["future_client_key"]
    );
    assert_eq!(
        record["payload"]["strokes"][0]["points"]
            .as_array()
            .unwrap()
            .len(),
        payload["strokes"][0]["points"].as_array().unwrap().len()
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn view_and_comment_rate_members_cannot_push_edit_graph_v23(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool).await;
    let project = create_project(&owner, "P").await;

    // The same v23 edit-graph change (same ~5 MiB payload): the role
    // check is per record type and must not depend on payload size.
    let payload = edit_graph_v23_payload(5 * 1024 * 1024);
    for role in ["view", "comment+rate"] {
        let member = join_with_role(&owner, project, role, "Bo").await;
        let change = edit_graph_change(payload.clone());
        let change_id = change["id"].as_str().unwrap().to_string();
        let response = push(&member, project, &[change]).await;
        assert_eq!(response.status(), StatusCode::OK);
        let json = body_json(response).await;
        assert_eq!(
            json["results"][0]["status"].as_str().unwrap(),
            "forbidden",
            "role {role} pushing an edit_graph change"
        );
        assert_eq!(json["results"][0]["id"].as_str().unwrap(), change_id);
    }

    // Nothing was stored: the owner's pull shows an empty change log.
    let response = owner
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let pulled = body_json(response).await;
    assert!(pulled["changes"].as_array().unwrap().is_empty());
}
