//! Server-initiated change notifications (change-notifications design):
//! an authenticated SSE stream per API key carrying *hints* that a
//! project's change log grew. Hints never carry change payloads; clients
//! pull the records over the existing REST pull, which remains the
//! authoritative sync path (delta spec: "Server Change Notifications").

use axum::Extension;
use axum::extract::State;
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use lumenark_hub_db as db;
use std::collections::HashSet;
use std::convert::Infallible;
use tokio::sync::{broadcast, mpsc};
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

/// A hint that a project's change log grew to `seq`. Published by change-log
/// writers (push, project deletion) after their transaction commits.
#[derive(Clone, Debug)]
pub struct ChangeHint {
    pub project_id: Uuid,
    pub seq: i64,
}

/// Messages a stream task sends to the SSE encoder. Kept separate from
/// axum's `Event` so tests can assert on content directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamMsg {
    /// Current head seq of a joined project, sent on connect and when
    /// membership gains a project.
    Head { project_id: Uuid, seq: i64 },
    /// The project's log grew to `seq`.
    Changes { project_id: Uuid, seq: i64 },
    /// Heartbeat comment keeping intermediaries from dropping idle streams.
    Ping,
}

/// Publish a hint to all open streams. Fire-and-forget: with no open
/// streams the send fails and is ignored (hints are best-effort; the next
/// pull recovers everything).
pub fn publish_hint(state: &AppState, project_id: Uuid, seq: i64) {
    let _ = state.events_tx.send(ChangeHint { project_id, seq });
}

/// Guard accounting one open stream against the per-key cap; the count is
/// released on drop (when the stream task ends, i.e. the client went away).
pub struct EventStreamGuard {
    state: AppState,
    key_id: Uuid,
}

impl Drop for EventStreamGuard {
    fn drop(&mut self) {
        if let Ok(mut counts) = self.state.event_stream_counts.lock() {
            if let Some(n) = counts.get_mut(&self.key_id) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    counts.remove(&self.key_id);
                }
            }
        }
    }
}

/// Acquire one stream slot for the key, enforcing the per-key cap
/// (design §4). Returns 429 when the cap is reached.
pub fn acquire_event_stream(state: &AppState, key_id: Uuid) -> Result<EventStreamGuard, ApiError> {
    let mut counts = state
        .event_stream_counts
        .lock()
        .map_err(|_| ApiError::internal("stream counter poisoned"))?;
    let n = counts.entry(key_id).or_insert(0);
    if *n >= state.max_event_streams_per_key {
        return Err(ApiError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "too_many_streams",
            "too many open notification streams for this key",
        ));
    }
    *n += 1;
    drop(counts);
    Ok(EventStreamGuard {
        state: state.clone(),
        key_id,
    })
}

/// `GET /api/v1/events` — the notification stream (design §2). Authenticated
/// by the bearer middleware (key id in extensions); exempt from the
/// per-minute request limiter (it is one long-lived request) and bounded by
/// the per-key stream cap instead.
pub async fn events_handler(
    State(state): State<AppState>,
    Extension(key_id): Extension<Uuid>,
) -> Result<Response, ApiError> {
    let guard = acquire_event_stream(&state, key_id)?;
    let (tx, rx) = mpsc::channel::<StreamMsg>(32);
    tokio::spawn(run_event_stream(state, key_id, guard, tx));
    let stream = ReceiverStream::new(rx).map(|msg| {
        Ok::<Event, Infallible>(match msg {
            StreamMsg::Head { project_id, seq } => Event::default()
                .event("head")
                .data(serde_json::json!({"project_id": project_id, "seq": seq}).to_string()),
            StreamMsg::Changes { project_id, seq } => Event::default()
                .event("changes")
                .data(serde_json::json!({"project_id": project_id, "seq": seq}).to_string()),
            StreamMsg::Ping => Event::default().comment("ping"),
        })
    });
    Ok(Sse::new(stream).into_response())
}

/// Send the on-connect head event for one project; false when the client
/// is gone.
async fn send_head(
    conn: &mut sqlx::PgConnection,
    tx: &mpsc::Sender<StreamMsg>,
    project_id: Uuid,
) -> bool {
    let seq = db::max_project_change_seq(conn, project_id)
        .await
        .unwrap_or(0);
    tx.send(StreamMsg::Head { project_id, seq }).await.is_ok()
}

/// Handle one broadcast hint: forward it when the key still collaborates
/// on the project (re-checked at send time so removals take effect
/// immediately, design §3). Returns false when the client is gone.
async fn handle_hint(
    conn: &mut sqlx::PgConnection,
    member_of: &mut HashSet<Uuid>,
    key_id: Uuid,
    hint: ChangeHint,
    tx: &mpsc::Sender<StreamMsg>,
) -> bool {
    if !member_of.contains(&hint.project_id) {
        return true;
    }
    match db::is_project_member(conn, hint.project_id, key_id).await {
        Ok(true) => tx
            .send(StreamMsg::Changes {
                project_id: hint.project_id,
                seq: hint.seq,
            })
            .await
            .is_ok(),
        Ok(false) => {
            member_of.remove(&hint.project_id);
            true
        }
        Err(err) => {
            eprintln!("lumenark-hub: events membership error: {err}");
            true
        }
    }
}

/// Heartbeat-tick membership refresh (design §3): additions start flowing
/// with a head event, removals stop, within one heartbeat interval.
/// Returns false when the client is gone.
async fn refresh_membership(
    conn: &mut sqlx::PgConnection,
    member_of: &mut HashSet<Uuid>,
    key_id: Uuid,
    tx: &mpsc::Sender<StreamMsg>,
) -> bool {
    match db::list_project_ids_for_key(conn, key_id).await {
        Ok(ids) => {
            let now: HashSet<Uuid> = ids.into_iter().collect();
            for project_id in now.difference(member_of) {
                if !send_head(conn, tx, *project_id).await {
                    return false;
                }
            }
            *member_of = now;
            true
        }
        Err(err) => {
            eprintln!("lumenark-hub: events membership error: {err}");
            true
        }
    }
}

/// The stream task: sends on-connect head events, then forwards hints for
/// projects the key still collaborates on, refreshed on each heartbeat
/// tick. Ends when the client disconnects (send fails) or the broadcast
/// channel closes; the guard releases the stream slot on drop.
pub async fn run_event_stream(
    state: AppState,
    key_id: Uuid,
    _guard: EventStreamGuard,
    tx: mpsc::Sender<StreamMsg>,
) {
    let mut conn = match state.pool.acquire().await {
        Ok(conn) => conn,
        Err(err) => {
            eprintln!("lumenark-hub: events stream db error: {err}");
            return;
        }
    };
    db::record_audit(&mut conn, Some(key_id), "events.connect", Some(key_id))
        .await
        .ok();

    // On-connect head events (design §2): current head seq per joined
    // project, so a reconnecting client can compare against its cursor.
    let mut member_of: HashSet<Uuid> = match db::list_project_ids_for_key(&mut conn, key_id).await {
        Ok(ids) => ids.into_iter().collect(),
        Err(err) => {
            eprintln!("lumenark-hub: events membership error: {err}");
            HashSet::new()
        }
    };
    for project_id in member_of.clone() {
        if !send_head(&mut conn, &tx, project_id).await {
            audit_disconnect(&state, key_id).await;
            return;
        }
    }

    let mut hints = state.events_tx.subscribe();
    let mut heartbeat = tokio::time::interval_at(
        tokio::time::Instant::now() + state.event_heartbeat,
        state.event_heartbeat,
    );
    loop {
        tokio::select! {
            hint = hints.recv() => {
                match hint {
                    Ok(hint) => {
                        if !handle_hint(&mut conn, &mut member_of, key_id, hint, &tx).await {
                            break;
                        }
                    }
                    // Lagging receiver: hints are best-effort (spec); the
                    // client's next pull recovers everything.
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                if tx.send(StreamMsg::Ping).await.is_err() {
                    break;
                }
                if !refresh_membership(&mut conn, &mut member_of, key_id, &tx).await {
                    break;
                }
            }
        }
    }
    audit_disconnect(&state, key_id).await;
}

async fn audit_disconnect(state: &AppState, key_id: Uuid) {
    if let Ok(mut conn) = state.pool.acquire().await {
        db::record_audit(&mut conn, Some(key_id), "events.disconnect", Some(key_id))
            .await
            .ok();
    }
}
