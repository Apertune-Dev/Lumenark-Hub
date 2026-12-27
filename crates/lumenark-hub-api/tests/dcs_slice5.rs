//! Desktop-client-support slice 5 (H5–H7): event hint audiences on
//! `GET /events`, rendition content versioning with cross-format
//! replacement (H6), and recovery-code renewal/rotation (H7).
#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use lumenark_hub_api::AppState;
use lumenark_hub_api::events::{self, StreamMsg};
use lumenark_hub_storage::RenditionStore;
use sqlx::PgPool;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(2);

/// Spawn a stream task for the key; returns the receiving end.
fn spawn_stream(state: &AppState, key_id: Uuid) -> mpsc::Receiver<StreamMsg> {
    let guard = events::acquire_event_stream(state, key_id).unwrap();
    let (tx, rx) = mpsc::channel(32);
    tokio::spawn(events::run_event_stream(state.clone(), key_id, guard, tx));
    rx
}

/// Let freshly spawned stream tasks run up to their broadcast
/// subscription. Hints published before a task subscribes are lost
/// (broadcast semantics; hints are best-effort by design), so tests that
/// trigger a hint without first waiting for a Head event must settle.
async fn settle_streams() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

async fn next_msg(rx: &mut mpsc::Receiver<StreamMsg>) -> StreamMsg {
    timeout(WAIT, rx.recv()).await.unwrap().unwrap()
}

/// Receive until the expected hint arrives, skipping heartbeats and
/// on-connect/heartbeat Head events (membership refreshes interleave).
async fn expect_hint(rx: &mut mpsc::Receiver<StreamMsg>, expected: StreamMsg) {
    for _ in 0..16 {
        match next_msg(rx).await {
            StreamMsg::Ping | StreamMsg::Head { .. } => continue,
            msg => {
                assert_eq!(msg, expected, "unexpected hint while waiting");
                return;
            }
        }
    }
    panic!("expected hint never arrived: {expected:?}");
}

/// Drain messages for a window; assert none is a hint (heartbeats and
/// Head refreshes are expected and allowed).
async fn assert_no_hints(rx: &mut mpsc::Receiver<StreamMsg>, window: Duration) {
    let deadline = tokio::time::Instant::now() + window;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return;
        }
        match timeout(remaining, rx.recv()).await {
            Ok(Some(StreamMsg::Ping)) => continue,
            Ok(Some(StreamMsg::Head { .. })) => continue,
            Ok(Some(msg)) => panic!("unexpected hint while none expected: {msg:?}"),
            Ok(None) => return,
            Err(_) => return,
        }
    }
}

/// Minimal JPEG-shaped bytes (FF D8 FF magic) for upload tests.
fn fake_jpeg() -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
    bytes.extend_from_slice(b"fake-jpeg-payload");
    bytes
}

/// Owner + project + two joined members (edit and view) with open streams.
/// Returns (owner, editor, viewer, project, state, owner_rx, editor_rx, viewer_rx).
#[allow(clippy::type_complexity)]
async fn setup_project_streams(
    pool: &PgPool,
) -> (
    TestClient,
    TestClient,
    TestClient,
    Uuid,
    AppState,
    mpsc::Receiver<StreamMsg>,
    mpsc::Receiver<StreamMsg>,
    mpsc::Receiver<StreamMsg>,
) {
    let (owner, _code, state) = TestClient::with_app_state(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let editor = join_with_role(&owner, project, "edit", "Ed").await;
    let viewer = join_with_role(&owner, project, "view", "Vi").await;
    let mut owner_rx = spawn_stream(&state, owner.key_id);
    let mut editor_rx = spawn_stream(&state, editor.key_id);
    let mut viewer_rx = spawn_stream(&state, viewer.key_id);
    // On-connect head events.
    for rx in [&mut owner_rx, &mut editor_rx, &mut viewer_rx] {
        assert_eq!(
            next_msg(rx).await,
            StreamMsg::Head {
                project_id: project,
                seq: 0
            }
        );
    }
    // Heads are sent just before the broadcast subscription; make sure
    // all three tasks have reached it before any hint is triggered.
    settle_streams().await;
    (
        owner, editor, viewer, project, state, owner_rx, editor_rx, viewer_rx,
    )
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_requested_reaches_edit_members_except_the_requester(pool: PgPool) {
    let (_owner, editor, _viewer, project, _state, mut owner_rx, mut editor_rx, mut viewer_rx) =
        setup_project_streams(&pool).await;

    let record_id = Uuid::new_v4();
    let body = serde_json::json!({"record_id": record_id, "file_kind": "original"}).to_string();
    let response = editor
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let request_id = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();

    // H5: members with the edit role (the owner has all rights) get the
    // hint; the requesting key and view-role members do not.
    expect_hint(
        &mut owner_rx,
        StreamMsg::FileRequested {
            project_id: project,
            request_id,
        },
    )
    .await;
    assert_no_hints(&mut editor_rx, Duration::from_millis(300)).await;
    assert_no_hints(&mut viewer_rx, Duration::from_millis(300)).await;
}

/// H11 (stream-shutdown-and-file-requested-audience slice 1): the
/// `file_requested` exclusion is per API key, not per user — the
/// requester's other computers (same user, different key) ARE told.
#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_requested_reaches_the_requesters_other_keys_not_the_requesting_key(pool: PgPool) {
    let (_owner, editor, _viewer, project, state, mut owner_rx, mut editor_rx, mut _viewer_rx) =
        setup_project_streams(&pool).await;

    // The editor pairs a second computer: same user, different key.
    let (_second_api_key, second_key_id) = pair_second_key(&editor).await;
    let second_key_id = Uuid::parse_str(&second_key_id).unwrap();
    let mut second_rx = spawn_stream(&state, second_key_id);
    assert_eq!(
        next_msg(&mut second_rx).await,
        StreamMsg::Head {
            project_id: project,
            seq: 0
        }
    );
    settle_streams().await;

    // The editor creates a file request with their FIRST key.
    let record_id = Uuid::new_v4();
    let body = serde_json::json!({"record_id": record_id, "file_kind": "original"}).to_string();
    let response = editor
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let request_id = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();

    // H11: the owner and the requester's OTHER key get the hint...
    let expected = StreamMsg::FileRequested {
        project_id: project,
        request_id,
    };
    expect_hint(&mut owner_rx, expected.clone()).await;
    expect_hint(&mut second_rx, expected).await;
    // ...but the requesting key's own stream does not.
    assert_no_hints(&mut editor_rx, Duration::from_millis(300)).await;
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_ready_reaches_only_the_requester(pool: PgPool) {
    let (owner, editor, _viewer, project, _state, mut owner_rx, mut editor_rx, mut viewer_rx) =
        setup_project_streams(&pool).await;

    let record_id = Uuid::new_v4();
    let body = serde_json::json!({"record_id": record_id, "file_kind": "original"}).to_string();
    let response = editor
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let request_id = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();
    // Drain the owner's file_requested hint.
    expect_hint(
        &mut owner_rx,
        StreamMsg::FileRequested {
            project_id: project,
            request_id,
        },
    )
    .await;

    // The owner (edit rights) fulfills the request.
    let response = owner
        .authed_raw(
            "PUT",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "application/octet-stream",
            vec![1, 2, 3, 4],
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // H5: only the requester's user is hinted.
    expect_hint(
        &mut editor_rx,
        StreamMsg::FileReady {
            project_id: project,
            request_id,
        },
    )
    .await;
    assert_no_hints(&mut owner_rx, Duration::from_millis(300)).await;
    assert_no_hints(&mut viewer_rx, Duration::from_millis(300)).await;
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn membership_hints_reach_only_the_affected_user(pool: PgPool) {
    let (owner, _code, state) = TestClient::with_app_state(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let guest = foreign_client(&owner, &pool).await;
    let mut owner_rx = spawn_stream(&state, owner.key_id);
    let mut guest_rx = spawn_stream(&state, guest.key_id);
    assert_eq!(
        next_msg(&mut owner_rx).await,
        StreamMsg::Head {
            project_id: project,
            seq: 0
        }
    );
    // The guest has no projects yet (no Head to wait for).
    settle_streams().await;

    // Redeem: the joiner is hinted, the owner is not.
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    expect_hint(
        &mut guest_rx,
        StreamMsg::Membership {
            project_id: project,
        },
    )
    .await;
    assert_no_hints(&mut owner_rx, Duration::from_millis(300)).await;

    // Role change: the affected member is hinted, the owner is not.
    let response = owner
        .authed(
            "PATCH",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            r#"{"role":"view"}"#,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    expect_hint(
        &mut guest_rx,
        StreamMsg::Membership {
            project_id: project,
        },
    )
    .await;
    assert_no_hints(&mut owner_rx, Duration::from_millis(300)).await;

    // Removal: the removed member is hinted (their client learns access
    // ended), the owner is not.
    let response = owner
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/collaborators/{}", guest.key_id),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    expect_hint(
        &mut guest_rx,
        StreamMsg::Membership {
            project_id: project,
        },
    )
    .await;
    assert_no_hints(&mut owner_rx, Duration::from_millis(300)).await;

    // Re-invite revives the membership; leaving hints the departing member.
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    expect_hint(
        &mut guest_rx,
        StreamMsg::Membership {
            project_id: project,
        },
    )
    .await;
    let response = guest
        .authed(
            "DELETE",
            &format!("/api/v1/projects/{project}/membership"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    expect_hint(
        &mut guest_rx,
        StreamMsg::Membership {
            project_id: project,
        },
    )
    .await;
    assert_no_hints(&mut owner_rx, Duration::from_millis(300)).await;
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn feedback_reaches_only_the_share_owner(pool: PgPool) {
    let (owner, _code, state) = TestClient::with_app_state(pool.clone()).await;
    let collection = create_collection(&owner, "C").await;
    let photo = create_photo(&owner, collection, "P").await;
    assert_eq!(
        upload_rendition(&owner, photo, "webp", &fake_webp())
            .await
            .status(),
        StatusCode::OK
    );
    let (share_id, token) = create_share(&owner, collection, "comment+rate").await;
    let stranger = foreign_client(&owner, &pool).await;
    let mut owner_rx = spawn_stream(&state, owner.key_id);
    let mut stranger_rx = spawn_stream(&state, stranger.key_id);
    // Neither user has projects (no Head to wait for).
    settle_streams().await;

    // A guest comments on the shared photo.
    let response = post_json(
        &owner,
        &format!("/s/{token}/photos/{photo}/comments"),
        r#"{"author_name":"Ann","body":"Nice shot"}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);

    // H5: only the share owner's user is hinted.
    expect_hint(&mut owner_rx, StreamMsg::Feedback { share_id }).await;
    assert_no_hints(&mut stranger_rx, Duration::from_millis(300)).await;
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn rendition_version_tracks_content_and_old_links_stay_valid(pool: PgPool) {
    let (client, _code) = TestClient::new(pool).await;
    let collection = create_collection(&client, "C").await;
    let photo = create_photo(&client, collection, "P").await;

    // First WebP upload; the response carries the content hash.
    let response = upload_rendition(&client, photo, "webp", &fake_webp()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let sha1 = json["sha256"].as_str().unwrap().to_string();
    let v1 = &sha1[..16];
    let (_share_id, token) = create_share(&client, collection, "read").await;

    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    let html = body_text(client.send(request).await).await;
    assert!(html.contains(&format!("renditions/{photo}.webp?v={v1}")));

    // Replace the picture with different bytes of the same format.
    let mut replacement = fake_webp();
    replacement.extend_from_slice(b"-v2");
    let response = upload_rendition(&client, photo, "webp", &replacement).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let sha2 = json["sha256"].as_str().unwrap().to_string();
    let v2 = &sha2[..16];
    assert_ne!(v1, v2, "the version must change with the content");

    // The gallery now links the new version.
    let request = Request::get(format!("/s/{token}"))
        .body(Body::empty())
        .unwrap();
    let html = body_text(client.send(request).await).await;
    assert!(html.contains(&format!("renditions/{photo}.webp?v={v2}")));
    assert!(!html.contains(&format!("renditions/{photo}.webp?v={v1}")));

    // H6: the old link still works (200, new bytes) but is no-cache; only
    // the current version gets the immutable year-long cache.
    let request = Request::get(format!("/s/{token}/renditions/{photo}.webp?v={v1}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .unwrap()
            .to_str()
            .unwrap(),
        "no-cache"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), replacement.as_slice());

    let request = Request::get(format!("/s/{token}/renditions/{photo}.webp?v={v2}"))
        .body(Body::empty())
        .unwrap();
    let response = client.send(request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cache = response
        .headers()
        .get(header::CACHE_CONTROL)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(cache.contains("immutable"));
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn uploading_one_format_removes_the_other(pool: PgPool) {
    let (client, _code, store) = TestClient::with_shared_store(pool.clone()).await;
    let collection = create_collection(&client, "C").await;
    let photo = create_photo(&client, collection, "P").await;
    let webp_key = lumenark_hub_storage::rendition_key(collection, photo, "webp");
    let jpeg_key = lumenark_hub_storage::rendition_key(collection, photo, "jpeg");

    assert_eq!(
        upload_rendition(&client, photo, "webp", &fake_webp())
            .await
            .status(),
        StatusCode::OK
    );
    assert!(store.exists(&webp_key).await.unwrap());

    // Uploading a JPEG removes the WebP row and file (H6): an old WebP
    // must not hide the newly uploaded JPEG in the gallery.
    assert_eq!(
        upload_rendition(&client, photo, "jpeg", &fake_jpeg())
            .await
            .status(),
        StatusCode::OK
    );
    assert!(!store.exists(&webp_key).await.unwrap());
    assert!(store.exists(&jpeg_key).await.unwrap());
    let formats: Vec<String> =
        sqlx::query_scalar("SELECT format FROM renditions WHERE photo_id = $1 ORDER BY format")
            .bind(photo)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(formats, vec!["jpeg".to_string()]);

    // The gallery serves only the JPEG now.
    let (_share_id, token) = create_share(&client, collection, "read").await;
    let request = Request::get(format!("/s/{token}/renditions/{photo}.webp"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::NOT_FOUND);
    let request = Request::get(format!("/s/{token}/renditions/{photo}.jpeg"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(request).await.status(), StatusCode::OK);

    // And the other way around: a new WebP removes the JPEG.
    assert_eq!(
        upload_rendition(&client, photo, "webp", &fake_webp())
            .await
            .status(),
        StatusCode::OK
    );
    assert!(!store.exists(&jpeg_key).await.unwrap());
    assert!(store.exists(&webp_key).await.unwrap());
    let formats: Vec<String> =
        sqlx::query_scalar("SELECT format FROM renditions WHERE photo_id = $1 ORDER BY format")
            .bind(photo)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(formats, vec!["webp".to_string()]);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn recover_returns_a_fresh_code_and_works_twice(pool: PgPool) {
    let (client, code1) = TestClient::new(pool).await;

    // First recovery: the response carries a NEW recovery code (H7).
    let key_b = generate_api_key();
    let body = serde_json::json!({"code": code1, "api_key": key_b, "label": "b"}).to_string();
    let response = post_json(&client, "/api/v1/recover", &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let code2 = json["recovery_code"].as_str().unwrap().to_string();
    assert_ne!(code1, code2);
    assert!(json["warning"].as_str().unwrap().contains("offline"));
    assert!(json["key_id"].as_str().is_some());

    // The old key is revoked.
    let response = client.authed("GET", "/api/v1/keys", "").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // The redeemed code is single-use.
    let key_c = generate_api_key();
    let body = serde_json::json!({"code": code1, "api_key": key_c, "label": "c"}).to_string();
    let response = post_json(&client, "/api/v1/recover", &body).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // H7: the new code works, so a second loss of all keys is recoverable.
    let key_d = generate_api_key();
    let body = serde_json::json!({"code": code2, "api_key": key_d, "label": "d"}).to_string();
    let response = post_json(&client, "/api/v1/recover", &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert!(json["recovery_code"].as_str().is_some());
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn recovery_code_rotation_is_owner_only_and_invalidates_the_old_code(pool: PgPool) {
    let (owner, code1) = TestClient::new(pool.clone()).await;
    let stranger = foreign_client(&owner, &pool).await;

    // Non-owner keys get 403.
    let response = stranger.authed("POST", "/api/v1/recovery-code", "").await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // The Hub owner rotates the code; it is returned exactly once.
    let response = owner.authed("POST", "/api/v1/recovery-code", "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    let code2 = json["recovery_code"].as_str().unwrap().to_string();
    assert_ne!(code1, code2);

    // The old code no longer works; the new one does.
    let key_b = generate_api_key();
    let body = serde_json::json!({"code": code1, "api_key": key_b, "label": "b"}).to_string();
    let response = post_json(&owner, "/api/v1/recover", &body).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let key_c = generate_api_key();
    let body = serde_json::json!({"code": code2, "api_key": key_c, "label": "c"}).to_string();
    let response = post_json(&owner, "/api/v1/recover", &body).await;
    assert_eq!(response.status(), StatusCode::OK);

    // H7: the rotation is audit-logged, but the code itself never is.
    let rotated: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'recovery.rotated'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rotated, 1);
    let leaked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE details::text LIKE '%' || $1 || '%' OR target::text LIKE '%' || $1 || '%'",
    )
    .bind(&code2)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        leaked, 0,
        "the recovery code must not appear in the audit log"
    );
}
