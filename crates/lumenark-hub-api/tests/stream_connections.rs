//! Stream-connections change (approved OpenSpec change
//! `push-serialization-stream-connections`, slice 2): an open event stream
//! must not hold a pool connection for its lifetime. Pre-fix, `run_event_stream`
//! acquired one connection at start and kept it forever, so ~max_connections
//! open streams exhausted the pool and blocked every API request. These tests
//! pin the fix with a deliberately tiny pool.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use lumenark_hub_api::AppState;
use lumenark_hub_api::events::{self, StreamMsg};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(5);

/// Spawn a stream task for the key; returns the receiving end.
fn spawn_stream(state: &AppState, key_id: Uuid) -> mpsc::Receiver<StreamMsg> {
    let guard = events::acquire_event_stream(state, key_id).unwrap();
    let (tx, rx) = mpsc::channel(32);
    tokio::spawn(events::run_event_stream(state.clone(), key_id, guard, tx));
    rx
}

/// Receive the next non-heartbeat message within the wait bound.
async fn next_hint(rx: &mut mpsc::Receiver<StreamMsg>) -> StreamMsg {
    loop {
        match timeout(WAIT, rx.recv()).await.unwrap().unwrap() {
            StreamMsg::Ping => continue,
            msg => return msg,
        }
    }
}

fn change_body(change_id: Uuid, record_id: Uuid) -> String {
    serde_json::json!({
        "base_cursor": 0,
        "changes": [{
            "id": change_id,
            "record_id": record_id,
            "record_type": "metadata_field",
            "field": "caption",
            "revision": 1,
            "client_timestamp": "2026-12-27T10:00:00Z",
            "payload": {"value": "x"}
        }]
    })
    .to_string()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn open_streams_do_not_exhaust_the_connection_pool(pool: PgPool) {
    // A pool with 2 connections (production uses 5; the pre-fix bug bit at
    // ~max_connections open streams). Built from the test database's own
    // connect options.
    let options = (*pool.connect_options()).clone();
    let small = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    let state = AppState::new(
        small,
        1000,
        Arc::new(MemoryStore::default()),
        10 * 1024 * 1024,
    )
    .with_event_heartbeat(Duration::from_millis(50));
    let state_clone = state.clone();
    let (client, _code) = TestClient::with_state(state).await;
    let project = create_project(&client, "P").await;

    // Open 4 streams on one key (the per-key cap) — twice what the pool has
    // connections for. Pre-fix, the first two streams pinned both
    // connections forever and everything below blocked.
    let mut rxs = Vec::new();
    for _ in 0..4 {
        rxs.push(spawn_stream(&state_clone, client.key_id));
    }
    // Every stream sends its on-connect Head for the joined project.
    for rx in &mut rxs {
        assert_eq!(
            next_hint(rx).await,
            StreamMsg::Head {
                project_id: project,
                seq: 0
            },
            "every stream connects and sends its head"
        );
    }

    // API requests stay responsive while all 4 streams are open (pre-fix
    // this blocked on the pinned connections and timed out).
    let response = timeout(WAIT, client.authed("GET", "/api/v1/keys", ""))
        .await
        .expect("API request blocked — open streams hold pool connections");
    assert_eq!(response.status(), StatusCode::OK);

    // Hints still reach every open stream.
    let body = change_body(Uuid::new_v4(), Uuid::new_v4());
    let response = client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/changes"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    for (i, rx) in rxs.iter_mut().enumerate() {
        assert_eq!(
            next_hint(rx).await,
            StreamMsg::Changes {
                project_id: project,
                seq: 1
            },
            "stream {i} receives the changes hint"
        );
    }

    // And requests still work after the hint storm.
    let response = timeout(WAIT, client.authed("GET", "/api/v1/keys", ""))
        .await
        .expect("API request blocked after hints");
    assert_eq!(response.status(), StatusCode::OK);
}
