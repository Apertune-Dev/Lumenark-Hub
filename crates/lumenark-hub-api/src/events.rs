//! Server-initiated change notifications (change-notifications design;
//! desktop-client-support slice 5, H5): an authenticated SSE stream per API
//! key carrying *hints* — that a project's change log grew, that a file was
//! requested or became ready, that a membership changed, or that a share
//! received gallery feedback. Hints never carry payloads; clients pull the
//! records over the existing REST APIs, which remain the authoritative sync
//! path. Each stream task filters hints by audience before forwarding.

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
use crate::routes::MemberRole;

/// A hint published to all open streams; each stream task filters it by
/// audience before forwarding (desktop-client-support slice 5, H5).
#[derive(Clone, Debug)]
pub enum EventHint {
    /// A project's change log grew to `seq`. Audience: project members.
    Changes { project_id: Uuid, seq: i64 },
    /// A file request was created. Audience: project members with the edit
    /// role, except the API key that created the request — the requester's
    /// other keys (same user) ARE notified (H11).
    FileRequested {
        project_id: Uuid,
        request_id: Uuid,
        requester_key_id: Uuid,
    },
    /// A file request was fulfilled. Audience: the requester's user only.
    FileReady {
        project_id: Uuid,
        request_id: Uuid,
        requester_user_id: Uuid,
    },
    /// A membership was added, removed, left, or changed role. Audience:
    /// the affected user only.
    Membership { project_id: Uuid, user_id: Uuid },
    /// A guest contributed to a share. Audience: the share owner's user only.
    Feedback { share_id: Uuid, owner_user_id: Uuid },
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
    /// A file request was created (H5).
    FileRequested { project_id: Uuid, request_id: Uuid },
    /// A file request was fulfilled (H5).
    FileReady { project_id: Uuid, request_id: Uuid },
    /// The user's membership changed (H5).
    Membership { project_id: Uuid },
    /// The user's share received gallery feedback (H5).
    Feedback { share_id: Uuid },
    /// Heartbeat comment keeping intermediaries from dropping idle streams.
    Ping,
}

/// Publish a hint to all open streams. Fire-and-forget: with no open
/// streams the send fails and is ignored (hints are best-effort; the next
/// pull recovers everything).
pub fn publish(state: &AppState, hint: EventHint) {
    let _ = state.events_tx.send(hint);
}

/// Publish a change-log growth hint (existing call sites).
pub fn publish_hint(state: &AppState, project_id: Uuid, seq: i64) {
    publish(state, EventHint::Changes { project_id, seq });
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
            StreamMsg::FileRequested {
                project_id,
                request_id,
            } => Event::default().event("file_requested").data(
                serde_json::json!({"project_id": project_id, "request_id": request_id}).to_string(),
            ),
            StreamMsg::FileReady {
                project_id,
                request_id,
            } => Event::default().event("file_ready").data(
                serde_json::json!({"project_id": project_id, "request_id": request_id}).to_string(),
            ),
            StreamMsg::Membership { project_id } => Event::default()
                .event("membership")
                .data(serde_json::json!({"project_id": project_id}).to_string()),
            StreamMsg::Feedback { share_id } => Event::default()
                .event("feedback")
                .data(serde_json::json!({"share_id": share_id}).to_string()),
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

/// Audience check for `file_requested` (H5): project members with the edit
/// role; the owner has all rights. The requesting key is excluded by the
/// caller (H11); the requester's other keys pass this check like any other
/// member's key.
async fn can_receive_file_requested(
    conn: &mut sqlx::PgConnection,
    project_id: Uuid,
    key_id: Uuid,
    user_id: Uuid,
) -> bool {
    match db::membership_state(conn, project_id, key_id).await {
        Ok(db::MembershipState::Owner) => true,
        Ok(db::MembershipState::Member) => {
            matches!(
                db::member_role(conn, project_id, user_id).await,
                Ok(Some(role)) if MemberRole::parse(&role) == Some(MemberRole::Edit)
            )
        }
        _ => false,
    }
}

/// Handle one broadcast hint: forward it when the stream's audience matches
/// (H5), re-checking membership at send time so removals take effect
/// immediately. Returns false when the client is gone.
async fn handle_event(
    conn: &mut sqlx::PgConnection,
    member_of: &mut HashSet<Uuid>,
    key_id: Uuid,
    user_id: Uuid,
    hint: EventHint,
    tx: &mpsc::Sender<StreamMsg>,
) -> bool {
    match hint {
        EventHint::Changes { project_id, seq } => {
            if !member_of.contains(&project_id) {
                return true;
            }
            match db::is_project_member(conn, project_id, key_id).await {
                Ok(true) => tx
                    .send(StreamMsg::Changes { project_id, seq })
                    .await
                    .is_ok(),
                Ok(false) => {
                    member_of.remove(&project_id);
                    true
                }
                Err(err) => {
                    eprintln!("lumenark-hub: events membership error: {err}");
                    true
                }
            }
        }
        EventHint::FileRequested {
            project_id,
            request_id,
            requester_key_id,
        } => {
            // H11: exclude only the requesting key; the requester's other
            // keys (same user) are notified.
            if key_id == requester_key_id {
                return true;
            }
            match can_receive_file_requested(conn, project_id, key_id, user_id).await {
                true => tx
                    .send(StreamMsg::FileRequested {
                        project_id,
                        request_id,
                    })
                    .await
                    .is_ok(),
                false => true,
            }
        }
        EventHint::FileReady {
            project_id,
            request_id,
            requester_user_id,
        } => {
            if user_id != requester_user_id {
                return true;
            }
            tx.send(StreamMsg::FileReady {
                project_id,
                request_id,
            })
            .await
            .is_ok()
        }
        EventHint::Membership {
            project_id,
            user_id: affected,
        } => {
            if user_id != affected {
                return true;
            }
            tx.send(StreamMsg::Membership { project_id }).await.is_ok()
        }
        EventHint::Feedback {
            share_id,
            owner_user_id,
        } => {
            if user_id != owner_user_id {
                return true;
            }
            tx.send(StreamMsg::Feedback { share_id }).await.is_ok()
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
/// Acquire a connection for one database touch, logging and returning None
/// on failure. Hints are best-effort (spec); the client's next pull recovers
/// everything, so a failed acquisition skips the touch rather than ending
/// the stream.
async fn acquire(state: &AppState) -> Option<sqlx::pool::PoolConnection<sqlx::Postgres>> {
    match state.pool.acquire().await {
        Ok(conn) => Some(conn),
        Err(err) => {
            eprintln!("lumenark-hub: events stream db error: {err}");
            None
        }
    }
}

/// On-connect burst (design §2): resolve the stream's user, audit the
/// connect, and send the current head seq of every joined project so a
/// reconnecting client can compare against its cursor. Uses one short-lived
/// pool acquisition — the connection drops when this returns. Returns None
/// when the stream must not start (key vanished, or the client went away
/// during the heads).
async fn on_connect(
    state: &AppState,
    key_id: Uuid,
    tx: &mpsc::Sender<StreamMsg>,
) -> Option<(Uuid, HashSet<Uuid>)> {
    let mut conn = acquire(state).await?;
    // The stream's user (H5 audiences are per user, not per key).
    let user_id = match db::find_device_key(&mut conn, key_id).await {
        Ok(Some(key)) => key.user_id,
        Ok(None) => {
            eprintln!("lumenark-hub: events stream key vanished");
            return None;
        }
        Err(err) => {
            eprintln!("lumenark-hub: events stream db error: {err}");
            return None;
        }
    };
    db::record_audit(&mut conn, Some(key_id), "events.connect", Some(key_id))
        .await
        .ok();
    let member_of: HashSet<Uuid> = match db::list_project_ids_for_key(&mut conn, key_id).await {
        Ok(ids) => ids.into_iter().collect(),
        Err(err) => {
            eprintln!("lumenark-hub: events membership error: {err}");
            HashSet::new()
        }
    };
    for project_id in &member_of {
        if !send_head(&mut conn, tx, *project_id).await {
            audit_disconnect(state, key_id).await;
            return None;
        }
    }
    Some((user_id, member_of))
}

pub async fn run_event_stream(
    state: AppState,
    key_id: Uuid,
    _guard: EventStreamGuard,
    tx: mpsc::Sender<StreamMsg>,
) {
    // Stream-connections change (design §6): a stream NEVER holds a pool
    // connection across loop iterations. The on-connect burst uses one
    // short-lived acquisition; each hint and each heartbeat then acquires
    // and releases around its own database touch, so any number of open
    // streams within the per-key cap cannot exhaust the pool or block API
    // requests.
    let Some((user_id, mut member_of)) = on_connect(&state, key_id, &tx).await else {
        return;
    };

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
                        // Acquire for this hint only; the connection drops
                        // when the arm ends.
                        let Some(mut conn) = acquire(&state).await else {
                            continue;
                        };
                        if !handle_event(&mut conn, &mut member_of, key_id, user_id, hint, &tx).await {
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
                let Some(mut conn) = acquire(&state).await else {
                    continue;
                };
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
