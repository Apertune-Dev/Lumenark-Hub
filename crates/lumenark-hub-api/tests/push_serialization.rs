//! Push-serialization change (approved OpenSpec change
//! `push-serialization-stream-connections`, slice 1): all change-log and
//! membership writers serialize on the project row lock, so sequence numbers
//! commit in assignment order and the conflict check runs inside the locked
//! transaction. These tests pin the two reported bugs (H9) and the
//! deletion-vs-push ordering.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Barrier;
use uuid::Uuid;

/// TestClient is not Clone; build a handle sharing the same app and key.
fn clone_client(c: &TestClient) -> TestClient {
    TestClient {
        app: c.app.clone(),
        api_key: c.api_key.clone(),
        key_id: c.key_id,
    }
}

fn push_body(change_id: Uuid, record_id: Uuid) -> String {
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
async fn simultaneous_same_field_pushes_give_one_accepted_one_conflict(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let member = join_with_role(&owner, project, "edit", "Bo").await;

    // Repeat the race: pre-fix (planning outside the transaction) some
    // iterations let both pushes read the same pre-push state and both be
    // accepted; with the project row lock (design §3) every iteration must
    // give exactly one accepted and one conflict.
    for _ in 0..10 {
        let record_id = Uuid::new_v4();
        let barrier = Arc::new(Barrier::new(2));
        let path = format!("/api/v1/projects/{project}/changes");

        let b1 = barrier.clone();
        let owner_push = {
            let client = clone_client(&owner);
            let body = push_body(Uuid::new_v4(), record_id);
            let path = path.clone();
            async move {
                b1.wait().await;
                let response = client.authed("POST", &path, &body).await;
                (response.status(), body_json(response).await)
            }
        };
        let b2 = barrier.clone();
        let member_push = {
            let client = clone_client(&member);
            let body = push_body(Uuid::new_v4(), record_id);
            let path = path.clone();
            async move {
                b2.wait().await;
                let response = client.authed("POST", &path, &body).await;
                (response.status(), body_json(response).await)
            }
        };

        let (ra, rb) = tokio::join!(owner_push, member_push);
        for (status, _) in [&ra, &rb] {
            assert_eq!(*status, StatusCode::OK, "push endpoint answers 200");
        }
        let statuses: Vec<&str> = [&ra.1, &rb.1]
            .iter()
            .map(|j| j["results"][0]["status"].as_str().unwrap())
            .collect();
        assert!(
            statuses.contains(&"accepted") && statuses.contains(&"conflict"),
            "expected one accepted and one conflict, got {statuses:?}"
        );
        // The conflict names the winner's seq.
        let both = [&ra.1, &rb.1];
        let conflict = both
            .iter()
            .find(|j| j["results"][0]["status"].as_str().unwrap() == "conflict")
            .unwrap();
        assert!(conflict["results"][0]["server_seq"].as_i64().unwrap() >= 1);

        // Exactly one change row exists for the record+field.
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM project_changes WHERE project_id = $1 AND record_id = $2 AND field = 'caption'",
        )
        .bind(project)
        .bind(record_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 1, "the losing push must not be stored");
    }
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn pull_during_parallel_pushes_receives_every_change(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;
    let project = create_project(&owner, "P").await;
    let member = join_with_role(&owner, project, "edit", "Bo").await;

    // N concurrent pushes of distinct changes plus one concurrent puller
    // hammering pulls. With serialized commits, seq assignment order equals
    // commit order, so the puller's cursor can never skip an accepted
    // change: the pulled seqs must be exactly 1..=N in order (pre-fix, an
    // out-of-order commit can make the cursor jump past an uncommitted
    // lower seq forever).
    const N: usize = 24;
    let barrier = Arc::new(Barrier::new(N + 1));
    let path = format!("/api/v1/projects/{project}/changes");
    let mut pushed_ids = Vec::new();
    let mut tasks = Vec::new();
    for i in 0..N {
        let client = if i % 2 == 0 {
            clone_client(&owner)
        } else {
            clone_client(&member)
        };
        let change_id = Uuid::new_v4();
        pushed_ids.push(change_id.to_string());
        let body = push_body(change_id, Uuid::new_v4());
        let b = barrier.clone();
        let path = path.clone();
        tasks.push(tokio::spawn(async move {
            b.wait().await;
            let response = client.authed("POST", &path, &body).await;
            (response.status(), body_json(response).await)
        }));
    }

    let puller = {
        let client = clone_client(&owner);
        let b = barrier.clone();
        let pull_path = format!("/api/v1/projects/{project}/changes");
        tokio::spawn(async move {
            b.wait().await;
            let mut cursor = 0i64;
            let mut seqs: Vec<i64> = Vec::new();
            let mut ids: Vec<String> = Vec::new();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            while seqs.len() < N && tokio::time::Instant::now() < deadline {
                let response = client
                    .authed("GET", &format!("{pull_path}?since={cursor}&limit=500"), "")
                    .await;
                assert_eq!(response.status(), StatusCode::OK);
                let json = body_json(response).await;
                let changes = json["changes"].as_array().unwrap();
                if changes.is_empty() {
                    // Yield rather than sleep: hammer pulls to maximize the
                    // chance of landing inside an out-of-order commit window.
                    tokio::task::yield_now().await;
                    continue;
                }
                for c in changes {
                    seqs.push(c["seq"].as_i64().unwrap());
                    ids.push(c["id"].as_str().unwrap().to_string());
                }
                cursor = json["cursor"].as_i64().unwrap();
            }
            (seqs, ids)
        })
    };

    for task in tasks {
        let (status, json) = task.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            json["results"][0]["status"].as_str().unwrap(),
            "accepted",
            "every distinct change must be accepted"
        );
    }
    let (seqs, ids) = puller.await.unwrap();

    assert_eq!(seqs.len(), N, "the puller received every change");
    assert_eq!(
        seqs,
        (1..=N as i64).collect::<Vec<_>>(),
        "seqs must be contiguous and in order — no cursor skip"
    );
    let mut sorted_ids = ids.clone();
    sorted_ids.sort();
    let mut expected = pushed_ids.clone();
    expected.sort();
    assert_eq!(sorted_ids, expected, "pulled ids match pushed ids");
}

#[sqlx::test(migrations = "../lumenark-hub-db/migrations")]
async fn deletion_serializes_with_push(pool: PgPool) {
    let (owner, _code) = TestClient::new(pool.clone()).await;

    // Repeatedly race a member push against the owner deleting the project.
    // Whatever the interleaving, the log must stay coherent: the tombstone
    // exists, no accepted change sits after it, and seqs are contiguous.
    for _ in 0..8 {
        let project = create_project(&owner, "P").await;
        let member = join_with_role(&owner, project, "edit", "Bo").await;
        let barrier = Arc::new(Barrier::new(2));
        let push_path = format!("/api/v1/projects/{project}/changes");
        let delete_path = format!("/api/v1/projects/{project}");

        let b1 = barrier.clone();
        let push = {
            let body = push_body(Uuid::new_v4(), Uuid::new_v4());
            async move {
                b1.wait().await;
                member.authed("POST", &push_path, &body).await.status()
            }
        };
        let b2 = barrier.clone();
        let delete = {
            let owner = clone_client(&owner);
            async move {
                b2.wait().await;
                owner.authed("DELETE", &delete_path, "").await.status()
            }
        };

        let (push_status, delete_status) = tokio::join!(push, delete);
        assert_eq!(delete_status, StatusCode::NO_CONTENT);
        assert!(
            push_status == StatusCode::OK || push_status == StatusCode::FORBIDDEN,
            "push either completes before the deletion (200) or fails after it with membership_ended (403), got {push_status}"
        );

        let rows: Vec<(i64, bool)> = sqlx::query_as(
            "SELECT seq, tombstone FROM project_changes WHERE project_id = $1 ORDER BY seq",
        )
        .bind(project)
        .fetch_all(&pool)
        .await
        .unwrap();
        let tombstone_seq = rows
            .iter()
            .find(|(_, tombstone)| *tombstone)
            .map(|(seq, _)| *seq)
            .expect("the deletion tombstone exists");
        assert!(
            rows.iter()
                .all(|(seq, tombstone)| *tombstone || *seq < tombstone_seq),
            "no accepted change may sit after the tombstone: {rows:?}"
        );
        let seqs: Vec<i64> = rows.iter().map(|(seq, _)| *seq).collect();
        // The sequence is table-global (shared across this test's projects),
        // so assert gap-freeness within this project's rows rather than
        // starting at 1.
        assert!(
            seqs.windows(2).all(|w| w[1] == w[0] + 1),
            "seqs stay contiguous within the project: {seqs:?}"
        );
    }
}
