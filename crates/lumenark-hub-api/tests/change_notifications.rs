//! Change-notifications tests (design §7): the SSE hint channel carries
//! head-on-connect and changes hints for collaborators only; pull behavior
//! is unchanged (covered by the existing suite).
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use lumenark_hub_api::AppState;
use lumenark_hub_api::events::{self, EventStreamGuard, StreamMsg};
use serde_json::Value;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(2);

/// Build a change record JSON payload (mirrors m4_sync.rs).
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

/// Push a batch of changes; asserts acceptance and returns the new cursor.
async fn push_ok(client: &TestClient, project: Uuid, base_cursor: i64, changes: &[Value]) -> i64 {
    let body = serde_json::json!({"base_cursor": base_cursor, "changes": changes}).to_string();
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["results"][0]["status"].as_str().unwrap(), "accepted");
    json["cursor"].as_i64().unwrap()
}

/// Spawn a stream task for the key; returns the receiving end.
fn spawn_stream(state: &AppState, key_id: Uuid) -> mpsc::Receiver<StreamMsg> {
    let guard = events::acquire_event_stream(state, key_id).unwrap();
    let (tx, rx) = mpsc::channel(32);
    tokio::spawn(events::run_event_stream(state.clone(), key_id, guard, tx));
    rx
}

/// Receive one message within the wait bound.
async fn next_msg(rx: &mut mpsc::Receiver<StreamMsg>) -> StreamMsg {
    timeout(WAIT, rx.recv()).await.unwrap().unwrap()
}

/// Receive the next non-heartbeat message (hints and pings interleave on
/// the same channel; a push round-trip can take longer than the test
/// heartbeat interval).
async fn next_hint(rx: &mut mpsc::Receiver<StreamMsg>) -> StreamMsg {
    loop {
        match next_msg(rx).await {
            StreamMsg::Ping => continue,
            msg => return msg,
        }
    }
}

/// Drain messages for a window; assert none is a Head/Changes hint
/// (heartbeats are expected and allowed).
async fn assert_no_hints(rx: &mut mpsc::Receiver<StreamMsg>, window: Duration) {
    let deadline = tokio::time::Instant::now() + window;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return;
        }
        match timeout(remaining, rx.recv()).await {
            Ok(Some(StreamMsg::Ping)) => continue,
            Ok(Some(msg)) => panic!("unexpected hint while none expected: {msg:?}"),
            Ok(None) => return,
            Err(_) => return,
        }
    }
}

/// Owner + guest collaborator + project + the shared AppState (mirrors
/// m4_sync.rs setup; the state lets tests drive stream tasks directly).
async fn setup_collaboration(pool: &PgPool) -> (TestClient, TestClient, Uuid, AppState) {
    let (owner, _code, state) = TestClient::with_app_state(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let guest = foreign_client(&owner, pool).await;
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    (owner, guest, project, state)
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn head_on_connect_then_changes_hint_on_push(pool: PgPool) {
    let (client, _code, state) = TestClient::with_app_state(pool).await;
    let project = create_project(&client, "P").await;
    let record = Uuid::new_v4();
    let cursor = push_ok(
        &client,
        project,
        0,
        &[change_json(Uuid::new_v4(), record, Some("caption"), 1)],
    )
    .await;
    assert_eq!(cursor, 1);

    let mut rx = spawn_stream(&state, client.key_id);
    // On connect: the current head seq for the joined project.
    assert_eq!(
        next_msg(&mut rx).await,
        StreamMsg::Head {
            project_id: project,
            seq: 1
        }
    );

    // Another push broadcasts a changes hint with the new head seq.
    let cursor = push_ok(
        &client,
        project,
        1,
        &[change_json(Uuid::new_v4(), record, Some("rating"), 2)],
    )
    .await;
    assert_eq!(cursor, 2);
    assert_eq!(
        next_hint(&mut rx).await,
        StreamMsg::Changes {
            project_id: project,
            seq: 2
        }
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn collaborator_receives_hints_non_collaborator_does_not(pool: PgPool) {
    let (owner, guest, project, state) = setup_collaboration(&pool).await;
    let mut guest_rx = spawn_stream(&state, guest.key_id);
    let mut owner_rx = spawn_stream(&state, owner.key_id);

    // Both collaborators get the on-connect head (empty log: seq 0).
    assert_eq!(
        next_msg(&mut guest_rx).await,
        StreamMsg::Head {
            project_id: project,
            seq: 0
        }
    );
    assert_eq!(
        next_msg(&mut owner_rx).await,
        StreamMsg::Head {
            project_id: project,
            seq: 0
        }
    );

    // Owner pushes: both collaborators are hinted.
    let record = Uuid::new_v4();
    push_ok(
        &owner,
        project,
        0,
        &[change_json(Uuid::new_v4(), record, Some("caption"), 1)],
    )
    .await;
    assert_eq!(
        next_hint(&mut guest_rx).await,
        StreamMsg::Changes {
            project_id: project,
            seq: 1
        }
    );
    assert_eq!(
        next_hint(&mut owner_rx).await,
        StreamMsg::Changes {
            project_id: project,
            seq: 1
        }
    );

    // A non-collaborator's stream gets no head and no hints — only pings.
    let outsider = foreign_client(&owner, &pool).await;
    let mut outsider_rx = spawn_stream(&state, outsider.key_id);
    push_ok(
        &owner,
        project,
        1,
        &[change_json(Uuid::new_v4(), record, Some("rating"), 2)],
    )
    .await;
    assert_no_hints(&mut outsider_rx, Duration::from_millis(300)).await;
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn removed_collaborator_stops_receiving_hints(pool: PgPool) {
    let (owner, guest, project, state) = setup_collaboration(&pool).await;
    let mut guest_rx = spawn_stream(&state, guest.key_id);
    assert_eq!(
        next_msg(&mut guest_rx).await,
        StreamMsg::Head {
            project_id: project,
            seq: 0
        }
    );

    // Owner removes the guest: H5 sends a `membership` hint to the
    // affected user so their client learns access ended.
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        next_hint(&mut guest_rx).await,
        StreamMsg::Membership {
            project_id: project
        }
    );

    // Then the owner pushes: the change hint is not forwarded (membership
    // re-checked at send time, design §3).
    let record = Uuid::new_v4();
    push_ok(
        &owner,
        project,
        0,
        &[change_json(Uuid::new_v4(), record, Some("caption"), 1)],
    )
    .await;
    assert_no_hints(&mut guest_rx, Duration::from_millis(300)).await;
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn heartbeat_pings_on_idle_stream(pool: PgPool) {
    let (client, _code, state) = TestClient::with_app_state(pool).await;
    // No projects: no head events, only heartbeat pings (50 ms interval).
    let mut rx = spawn_stream(&state, client.key_id);
    assert_eq!(next_msg(&mut rx).await, StreamMsg::Ping);
    assert_eq!(next_msg(&mut rx).await, StreamMsg::Ping);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn stream_cap_is_enforced_per_key(pool: PgPool) {
    let state = AppState::new(
        pool,
        1000,
        Arc::new(common::MemoryStore::default()),
        10 * 1024 * 1024,
    )
    .with_max_event_streams_per_key(2);
    let key_id = Uuid::new_v4();

    let _g1: EventStreamGuard = events::acquire_event_stream(&state, key_id).unwrap();
    let _g2: EventStreamGuard = events::acquire_event_stream(&state, key_id).unwrap();
    let err = match events::acquire_event_stream(&state, key_id) {
        Ok(_) => panic!("expected the stream cap to be enforced"),
        Err(err) => err,
    };
    assert_eq!(err.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(err.code, "too_many_streams");

    // Releasing a guard (drop) frees a slot.
    drop(_g1);
    let _g3 = events::acquire_event_stream(&state, key_id).unwrap();

    // A different key has its own budget.
    let _g_other = events::acquire_event_stream(&state, Uuid::new_v4()).unwrap();
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn http_layer_auth_and_content_type(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;

    // No bearer key: 401 from the auth middleware.
    let request = axum::http::Request::get("/api/v1/events")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // Authenticated: 200 SSE response.
    let request = client.authed_request("GET", "/api/v1/events", "");
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        content_type.starts_with("text/event-stream"),
        "unexpected content type: {content_type}"
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn connect_and_disconnect_are_audited(pool: PgPool) {
    let (client, _code, state) = TestClient::with_app_state(pool).await;
    let mut rx = spawn_stream(&state, client.key_id);
    // No projects: first message is a heartbeat ping.
    assert_eq!(next_msg(&mut rx).await, StreamMsg::Ping);

    // Dropping the receiver simulates the client going away; the task
    // notices on its next send and audits the disconnect.
    drop(rx);
    let mut found = false;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let response = client.authed("GET", "/api/v1/audit", "").await;
        let json = body_json(response).await;
        let actions: Vec<&str> = json
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["action"].as_str().unwrap())
            .collect();
        if actions.contains(&"events.connect") && actions.contains(&"events.disconnect") {
            found = true;
            break;
        }
    }
    assert!(found, "events.connect/disconnect missing from audit log");
}
