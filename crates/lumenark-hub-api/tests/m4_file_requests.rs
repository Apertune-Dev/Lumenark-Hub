//! End-to-end HTTP tests for M4 slice 4 (design §4): store-and-forward
//! file requests — queue until a holder syncs, fulfillment upload,
//! requester-only download with delete-after-delivery, cancellation,
//! size caps, authorization, and housekeeping.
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

/// Set up an owner, a collaborating guest, their project, and the shared
/// in-memory store for relay assertions.
async fn setup(pool: &PgPool) -> (TestClient, TestClient, Uuid, Arc<MemoryStore>) {
    let (owner, _code, store) = TestClient::with_shared_store(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let guest = foreign_client(&owner, pool).await;
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    (owner, guest, project, store)
}

async fn request_file(client: &TestClient, project: Uuid, record_id: Uuid) -> Response<Body> {
    let body = format!(r#"{{"record_id":"{record_id}"}}"#);
    client
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await
}

async fn get_status(client: &TestClient, request_id: Uuid) -> Response<Body> {
    client
        .authed("GET", &format!("/api/v1/file-requests/{request_id}"), "")
        .await
}

async fn upload_file(client: &TestClient, request_id: Uuid, bytes: &[u8]) -> Response<Body> {
    client
        .authed_raw(
            "PUT",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "application/octet-stream",
            bytes.to_vec(),
        )
        .await
}

async fn download_file(client: &TestClient, request_id: Uuid) -> Response<Body> {
    client
        .authed(
            "GET",
            &format!("/api/v1/file-requests/{request_id}/file"),
            "",
        )
        .await
}

async fn body_bytes(response: Response<Body>) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}

/// The pending file requests surfaced in a pull response.
async fn pull_pending(client: &TestClient, project: Uuid) -> Vec<Value> {
    let response = client
        .authed(
            "GET",
            &format!("/api/v1/projects/{project}/changes?since=0"),
            "",
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    json["pending_file_requests"].as_array().unwrap().clone()
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_request_lifecycle_queue_fulfill_download(pool: PgPool) {
    let (owner, guest, project, store) = setup(&pool).await;
    let record = Uuid::new_v4();
    let relay = lumenark_hub_storage::relay_key;

    // Guest requests a file; it queues as pending (no holder online yet).
    let response = request_file(&guest, project, record).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let json = body_json(response).await;
    let request_id = Uuid::parse_str(json["id"].as_str().unwrap()).unwrap();
    assert_eq!(json["status"].as_str().unwrap(), "pending");
    assert_eq!(json["file_kind"].as_str().unwrap(), "original");

    // Download while pending: 409, nothing leaked.
    assert_eq!(
        download_file(&guest, request_id).await.status(),
        StatusCode::CONFLICT
    );

    // The holder learns of the request on their next sync (pull).
    let pending = pull_pending(&owner, project).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["id"].as_str().unwrap(), request_id.to_string());
    assert_eq!(
        pending[0]["record_id"].as_str().unwrap(),
        record.to_string()
    );
    assert_eq!(
        pending[0]["requested_by_key_id"].as_str().unwrap(),
        guest.key_id.to_string()
    );

    // The holder uploads the file; the request becomes ready.
    let bytes = b"fake-original-file-bytes";
    let response = upload_file(&owner, request_id, bytes).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["status"].as_str().unwrap(),
        "ready"
    );
    assert!(store.exists(&relay(request_id)).await.unwrap());

    // No longer pending in pull responses.
    assert!(pull_pending(&owner, project).await.is_empty());

    // Download is requester-only: the owner (a member) gets 404.
    assert_eq!(
        download_file(&owner, request_id).await.status(),
        StatusCode::NOT_FOUND
    );

    // The requester downloads: bytes match, relay copy deleted after.
    let response = download_file(&guest, request_id).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"].to_str().unwrap(),
        "application/octet-stream"
    );
    assert_eq!(body_bytes(response).await, bytes.to_vec());
    assert!(!store.exists(&relay(request_id)).await.unwrap());

    // Status is delivered; further downloads 404; re-fulfillment 409s.
    let response = get_status(&guest, request_id).await;
    assert_eq!(
        body_json(response).await["status"].as_str().unwrap(),
        "delivered"
    );
    assert_eq!(
        download_file(&guest, request_id).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload_file(&owner, request_id, bytes).await.status(),
        StatusCode::CONFLICT
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_request_authorization_matrix(pool: PgPool) {
    let (owner, guest, project, _store) = setup(&pool).await;
    let record = Uuid::new_v4();
    let foreign = foreign_client(&owner, &pool).await;

    let response = request_file(&guest, project, record).await;
    let request_id = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();

    // Non-members get 404 on every file-request endpoint.
    assert_eq!(
        request_file(&foreign, project, record).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_status(&foreign, request_id).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload_file(&foreign, request_id, b"x").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        download_file(&foreign, request_id).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        foreign
            .authed("DELETE", &format!("/api/v1/file-requests/{request_id}"), "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // The owner (member, not requester) may see status but not download.
    assert_eq!(
        get_status(&owner, request_id).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        download_file(&owner, request_id).await.status(),
        StatusCode::NOT_FOUND
    );

    // Missing project and missing request are indistinguishable 404s.
    assert_eq!(
        request_file(&guest, Uuid::new_v4(), record).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_status(&guest, Uuid::new_v4()).await.status(),
        StatusCode::NOT_FOUND
    );

    // Bad file_kind is rejected.
    let body = format!(r#"{{"record_id":"{record}","file_kind":"bogus"}}"#);
    let response = guest
        .authed(
            "POST",
            &format!("/api/v1/projects/{project}/file-requests"),
            &body,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn file_request_size_cap_and_empty_body(pool: PgPool) {
    // Owner with a 16-byte relay cap; the guest shares the same app/state.
    let (owner, _code, store) = TestClient::with_relay_limit(pool.clone(), 16).await;
    let project = create_project(&owner, "P").await;
    let guest = foreign_client(&owner, &pool).await;
    let code = create_invite_code(&owner, project).await;
    assert_eq!(redeem_invite(&guest, &code).await.status(), StatusCode::OK);
    let _ = store;

    let record = Uuid::new_v4();
    let response = request_file(&guest, project, record).await;
    let request_id = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();

    // Over the cap: 413. Empty: 400. At the cap: accepted.
    assert_eq!(
        upload_file(&owner, request_id, &[0u8; 17]).await.status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        upload_file(&owner, request_id, b"").await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload_file(&owner, request_id, &[0u8; 16]).await.status(),
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn cancel_purges_relay_copy(pool: PgPool) {
    let (owner, guest, project, store) = setup(&pool).await;
    let record = Uuid::new_v4();
    let relay = lumenark_hub_storage::relay_key;

    // Requester cancels a ready request: relay copy purged.
    let response = request_file(&guest, project, record).await;
    let request_id = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        upload_file(&owner, request_id, b"bytes").await.status(),
        StatusCode::OK
    );
    assert!(store.exists(&relay(request_id)).await.unwrap());

    let response = guest
        .authed("DELETE", &format!("/api/v1/file-requests/{request_id}"), "")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(!store.exists(&relay(request_id)).await.unwrap());
    assert_eq!(
        body_json(get_status(&guest, request_id).await).await["status"]
            .as_str()
            .unwrap(),
        "cancelled"
    );
    assert_eq!(
        download_file(&guest, request_id).await.status(),
        StatusCode::NOT_FOUND
    );
    // Cancelling again 404s.
    assert_eq!(
        guest
            .authed("DELETE", &format!("/api/v1/file-requests/{request_id}"), "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // The owner (not the requester) may also cancel.
    let response = request_file(&guest, project, record).await;
    let second = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        owner
            .authed("DELETE", &format!("/api/v1/file-requests/{second}"), "")
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn housekeeping_cancels_stale_requests_and_purges(pool: PgPool) {
    let (owner, guest, project, store) = setup(&pool).await;
    let record = Uuid::new_v4();
    let relay = lumenark_hub_storage::relay_key;
    let ttl = 7 * 24 * 60 * 60; // 7 days, the default

    // One ready-stale request (relay copy present), one pending-stale,
    // one fresh pending request.
    let response = request_file(&guest, project, record).await;
    let ready_stale = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        upload_file(&owner, ready_stale, b"bytes").await.status(),
        StatusCode::OK
    );
    let response = request_file(&guest, project, record).await;
    let pending_stale = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();
    let response = request_file(&guest, project, record).await;
    let fresh = Uuid::parse_str(body_json(response).await["id"].as_str().unwrap()).unwrap();

    // Age the two stale requests beyond the TTL.
    for id in [ready_stale, pending_stale] {
        sqlx::query(
            "UPDATE file_requests SET created_at = now() - interval '10 days',
                 ready_at = CASE WHEN ready_at IS NOT NULL
                                 THEN now() - interval '10 days' ELSE NULL END
             WHERE id = $1",
        )
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }

    let dyn_store: Arc<dyn RenditionStore> = store.clone();
    let cancelled = lumenark_hub_api::maintenance::housekeep_file_requests(&pool, &dyn_store, ttl)
        .await
        .unwrap();
    assert_eq!(cancelled, 2);

    // Stale requests cancelled, relay copy purged; the fresh one untouched.
    assert_eq!(
        body_json(get_status(&guest, ready_stale).await).await["status"]
            .as_str()
            .unwrap(),
        "cancelled"
    );
    assert_eq!(
        body_json(get_status(&guest, pending_stale).await).await["status"]
            .as_str()
            .unwrap(),
        "cancelled"
    );
    assert!(!store.exists(&relay(ready_stale)).await.unwrap());
    assert_eq!(
        body_json(get_status(&guest, fresh).await).await["status"]
            .as_str()
            .unwrap(),
        "pending"
    );

    // A second pass cancels nothing.
    let cancelled = lumenark_hub_api::maintenance::housekeep_file_requests(&pool, &dyn_store, ttl)
        .await
        .unwrap();
    assert_eq!(cancelled, 0);
}
