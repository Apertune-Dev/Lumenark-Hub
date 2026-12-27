//! Integration tests for the M4 collaboration schema and queries, against a
//! real PostgreSQL (dev container or CI service; `DATABASE_URL` must be set).
//! Test helpers panic on failure by design; production code bans unwrap
//! (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
#![allow(clippy::unwrap_used)]

use chrono::{Duration, Utc};
use lumenark_hub_db::{
    FileRequestRow, NewProjectChange, ProjectChangeRow, add_collaborator, add_device_key_with_hash,
    cancel_file_request, claim_project_invite_code, create_file_request, create_project,
    create_user, find_conflicting_change, find_file_request, find_project,
    find_project_invite_code, find_user_display_name, insert_project_change,
    insert_project_invite_code, is_project_member, is_project_owner, list_collaborators,
    list_pending_file_requests, list_project_changes_since, list_projects_for_user,
    mark_file_request_delivered, mark_file_request_ready, max_project_change_seq,
    record_invite_failure, remove_collaborator, set_user_display_name, soft_delete_project,
    update_project,
};
use sqlx::PgPool;
use uuid::Uuid;

/// Set up two users with one bearer key each; returns
/// (owner_user, owner_key, other_user, other_key).
async fn setup_users(conn: &mut sqlx::PgConnection) -> (Uuid, Uuid, Uuid, Uuid) {
    let owner_user = create_user(conn).await.unwrap();
    let owner_key =
        add_device_key_with_hash(conn, owner_user, &[1u8; 32], "owner-key", "bearer-v1")
            .await
            .unwrap();
    let other_user = create_user(conn).await.unwrap();
    let other_key =
        add_device_key_with_hash(conn, other_user, &[2u8; 32], "other-key", "bearer-v1")
            .await
            .unwrap();
    (owner_user, owner_key, other_user, other_key)
}

/// Build a change record with sensible defaults.
fn change(
    project_id: Uuid,
    author_key_id: Uuid,
    record_id: Uuid,
    field: Option<&str>,
) -> NewProjectChange {
    NewProjectChange {
        id: Uuid::new_v4(),
        project_id,
        record_id,
        record_type: "metadata_field".to_string(),
        field: field.map(str::to_string),
        revision: 1,
        author_key_id,
        author_display_name: "Ann".to_string(),
        client_timestamp: Utc::now(),
        schema_version: 1,
        payload: serde_json::json!({"value": "x"}),
        tombstone: false,
        resolution: None,
        delete_files: false,
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn project_crud_settings_and_soft_delete(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (owner_user, owner_key, other_user, other_key) = setup_users(&mut conn).await;

    // Defaults per design: original sync off, cache TTL 1 day.
    let project = create_project(&mut conn, owner_user, "Trip", false, 86400, false)
        .await
        .unwrap();
    let found = find_project(&mut conn, project).await.unwrap().unwrap();
    assert_eq!(found.name, "Trip");
    assert!(!found.original_sync_enabled);
    assert_eq!(found.file_cache_ttl_seconds, 86400);
    assert!(found.deleted_at.is_none());

    // Owner sees the project; an unrelated user does not.
    assert_eq!(
        list_projects_for_user(&mut conn, owner_user)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        list_projects_for_user(&mut conn, other_user)
            .await
            .unwrap()
            .is_empty()
    );

    // Partial settings update keeps other fields.
    assert!(
        update_project(&mut conn, project, None, Some(true), None, None)
            .await
            .unwrap()
    );
    let updated = find_project(&mut conn, project).await.unwrap().unwrap();
    assert!(updated.original_sync_enabled);
    assert_eq!(updated.file_cache_ttl_seconds, 86400);
    assert_eq!(updated.name, "Trip");
    assert!(
        update_project(&mut conn, project, Some("Alps"), None, Some(3600), None)
            .await
            .unwrap()
    );
    let updated = find_project(&mut conn, project).await.unwrap().unwrap();
    assert_eq!(updated.name, "Alps");
    assert_eq!(updated.file_cache_ttl_seconds, 3600);

    // Membership: owner's keys are members; unrelated keys are not.
    assert!(
        is_project_member(&mut conn, project, owner_key)
            .await
            .unwrap()
    );
    assert!(
        is_project_owner(&mut conn, project, owner_key)
            .await
            .unwrap()
    );
    assert!(
        !is_project_member(&mut conn, project, other_key)
            .await
            .unwrap()
    );
    assert!(
        !is_project_owner(&mut conn, project, other_key)
            .await
            .unwrap()
    );

    // Soft delete: hidden from lists, membership revoked, row kept.
    assert!(soft_delete_project(&mut conn, project).await.unwrap());
    assert!(!soft_delete_project(&mut conn, project).await.unwrap());
    assert!(
        list_projects_for_user(&mut conn, owner_user)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        !is_project_member(&mut conn, project, owner_key)
            .await
            .unwrap()
    );
    assert!(
        find_project(&mut conn, project)
            .await
            .unwrap()
            .unwrap()
            .deleted_at
            .is_some()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn collaborator_add_list_remove(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (owner_user, owner_key, other_user, other_key) = setup_users(&mut conn).await;
    let project = create_project(&mut conn, owner_user, "P", false, 86400, false)
        .await
        .unwrap();
    set_user_display_name(&mut conn, other_user, "Bo")
        .await
        .unwrap();

    assert!(
        !is_project_member(&mut conn, project, other_key)
            .await
            .unwrap()
    );
    assert!(
        add_collaborator(&mut conn, project, other_key, other_user, "edit")
            .await
            .unwrap()
    );
    // Duplicate add is a no-op.
    assert!(
        !add_collaborator(&mut conn, project, other_key, other_user, "edit")
            .await
            .unwrap()
    );
    assert!(
        is_project_member(&mut conn, project, other_key)
            .await
            .unwrap()
    );
    assert!(
        !is_project_owner(&mut conn, project, other_key)
            .await
            .unwrap()
    );

    // The collaborator's user sees the project in their list.
    assert_eq!(
        list_projects_for_user(&mut conn, other_user)
            .await
            .unwrap()
            .len(),
        1
    );

    let collaborators = list_collaborators(&mut conn, project).await.unwrap();
    assert_eq!(collaborators.len(), 1);
    assert_eq!(collaborators[0].key_id, other_key);
    assert_eq!(collaborators[0].key_label, "other-key");
    assert_eq!(collaborators[0].display_name, "Bo");

    // Removal is effective immediately.
    assert!(
        remove_collaborator(&mut conn, project, other_key)
            .await
            .unwrap()
    );
    assert!(
        !remove_collaborator(&mut conn, project, other_key)
            .await
            .unwrap()
    );
    assert!(
        !is_project_member(&mut conn, project, other_key)
            .await
            .unwrap()
    );
    assert!(
        list_projects_for_user(&mut conn, other_user)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        list_collaborators(&mut conn, project)
            .await
            .unwrap()
            .is_empty()
    );

    // The owner is unaffected.
    assert!(
        is_project_member(&mut conn, project, owner_key)
            .await
            .unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn invite_code_single_use_expiry_and_attempt_limit(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (owner_user, owner_key, _other_user, other_key) = setup_users(&mut conn).await;
    let project = create_project(&mut conn, owner_user, "P", false, 86400, false)
        .await
        .unwrap();

    // Single-use: first claim succeeds, second fails.
    let code = insert_project_invite_code(
        &mut conn,
        project,
        &[9u8; 32],
        owner_key,
        "edit",
        Utc::now() + Duration::minutes(15),
    )
    .await
    .unwrap();
    let found = find_project_invite_code(&mut conn, &[9u8; 32])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, code);
    assert_eq!(found.project_id, project);
    assert!(found.redeemed_by_key_id.is_none());
    assert!(
        claim_project_invite_code(&mut conn, code, other_key)
            .await
            .unwrap()
    );
    assert!(
        !claim_project_invite_code(&mut conn, code, other_key)
            .await
            .unwrap()
    );
    let redeemed = find_project_invite_code(&mut conn, &[9u8; 32])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(redeemed.redeemed_by_key_id, Some(other_key));

    // Expired codes cannot be claimed.
    let expired = insert_project_invite_code(
        &mut conn,
        project,
        &[8u8; 32],
        owner_key,
        "edit",
        Utc::now() - Duration::minutes(1),
    )
    .await
    .unwrap();
    assert!(
        !claim_project_invite_code(&mut conn, expired, other_key)
            .await
            .unwrap()
    );

    // Five failed attempts invalidate the code (pairing-code pattern).
    let limited = insert_project_invite_code(
        &mut conn,
        project,
        &[7u8; 32],
        owner_key,
        "edit",
        Utc::now() + Duration::minutes(15),
    )
    .await
    .unwrap();
    for expected in 1..=5 {
        assert_eq!(
            record_invite_failure(&mut conn, limited).await.unwrap(),
            expected
        );
    }
    assert!(
        !claim_project_invite_code(&mut conn, limited, other_key)
            .await
            .unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn change_log_dedup_and_cursor_pagination(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (owner_user, owner_key, _other_user, _other_key) = setup_users(&mut conn).await;
    let project = create_project(&mut conn, owner_user, "P", false, 86400, false)
        .await
        .unwrap();
    let record = Uuid::new_v4();

    assert_eq!(max_project_change_seq(&mut conn, project).await.unwrap(), 0);

    // Append three changes; seq grows monotonically.
    let mut seqs = Vec::new();
    for _ in 0..3 {
        let c = change(project, owner_key, record, Some("caption"));
        let seq = insert_project_change(&mut conn, &c).await.unwrap().unwrap();
        seqs.push(seq);
    }
    assert!(seqs[0] < seqs[1] && seqs[1] < seqs[2]);
    assert_eq!(
        max_project_change_seq(&mut conn, project).await.unwrap(),
        seqs[2]
    );

    // Idempotent push: the same client-generated id is not stored twice.
    let dup = change(project, owner_key, record, Some("caption"));
    let first = insert_project_change(&mut conn, &dup)
        .await
        .unwrap()
        .unwrap();
    assert!(
        insert_project_change(&mut conn, &dup)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        max_project_change_seq(&mut conn, project).await.unwrap(),
        first
    );

    // Cursor pagination: since + limit walk the log in delivery order.
    let page1 = list_project_changes_since(&mut conn, project, 0, 2)
        .await
        .unwrap();
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0].seq, seqs[0]);
    assert_eq!(page1[1].seq, seqs[1]);
    let page2 = list_project_changes_since(&mut conn, project, page1[1].seq, 10)
        .await
        .unwrap();
    assert_eq!(page2.len(), 2);
    assert_eq!(page2[0].seq, seqs[2]);
    assert_eq!(page2[1].seq, first);
    assert!(
        list_project_changes_since(&mut conn, project, first, 10)
            .await
            .unwrap()
            .is_empty()
    );

    // Row contents round-trip, including NULL field and tombstone.
    let mut tombstone = change(project, owner_key, record, None);
    tombstone.tombstone = true;
    tombstone.record_type = "photo".to_string();
    insert_project_change(&mut conn, &tombstone).await.unwrap();
    let rows: Vec<ProjectChangeRow> = list_project_changes_since(&mut conn, project, first, 10)
        .await
        .unwrap();
    let last = rows.last().unwrap();
    assert_eq!(last.field, None);
    assert!(last.tombstone);
    assert_eq!(last.record_type, "photo");
    assert_eq!(last.author_display_name, "Ann");
    assert_eq!(last.payload, serde_json::json!({"value": "x"}));
}

#[sqlx::test(migrations = "./migrations")]
async fn conflict_lookup_semantics(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (owner_user, owner_key, _other_user, other_key) = setup_users(&mut conn).await;
    let project = create_project(&mut conn, owner_user, "P", false, 86400, false)
        .await
        .unwrap();
    let record = Uuid::new_v4();
    let other_record = Uuid::new_v4();

    // Server change A (seq 1) to (record, caption), then B (seq 2) to the
    // same field, then C (seq 3) to a different field of the same record.
    let a = change(project, owner_key, record, Some("caption"));
    let seq_a = insert_project_change(&mut conn, &a).await.unwrap().unwrap();
    let b = change(project, other_key, record, Some("caption"));
    let seq_b = insert_project_change(&mut conn, &b).await.unwrap().unwrap();
    let c = change(project, other_key, record, Some("rating"));
    insert_project_change(&mut conn, &c).await.unwrap();

    let incoming = Uuid::new_v4();

    // Same (record, field) after the base cursor: conflict, newest first.
    let found = find_conflicting_change(&mut conn, project, record, Some("caption"), 0, incoming)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.seq, seq_b);
    assert_eq!(found.id, b.id);

    // Base cursor past A but before B still conflicts with B.
    let found =
        find_conflicting_change(&mut conn, project, record, Some("caption"), seq_a, incoming)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(found.seq, seq_b);

    // Base cursor at/after the newest server change: no conflict.
    assert!(
        find_conflicting_change(&mut conn, project, record, Some("caption"), seq_b, incoming)
            .await
            .unwrap()
            .is_none()
    );

    // Different field of the same record: no conflict (merges cleanly).
    assert!(
        find_conflicting_change(&mut conn, project, record, Some("keywords"), 0, incoming)
            .await
            .unwrap()
            .is_none()
    );

    // Different record: no conflict.
    assert!(
        find_conflicting_change(
            &mut conn,
            project,
            other_record,
            Some("caption"),
            0,
            incoming
        )
        .await
        .unwrap()
        .is_none()
    );

    // Record-level (NULL field) changes conflict only with NULL-field
    // changes to the same record (IS NOT DISTINCT FROM semantics).
    let d = change(project, owner_key, record, None);
    insert_project_change(&mut conn, &d).await.unwrap();
    assert!(
        find_conflicting_change(&mut conn, project, record, None, 0, incoming)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        find_conflicting_change(&mut conn, project, record, Some("caption"), 0, d.id)
            .await
            .unwrap()
            .is_some()
    );

    // The excluded change id never conflicts with itself (idempotent retry).
    assert!(
        find_conflicting_change(&mut conn, project, record, Some("caption"), 0, b.id)
            .await
            .unwrap()
            .map(|row| row.id != b.id)
            .unwrap_or(true)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn file_request_status_transitions(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (owner_user, owner_key, _other_user, other_key) = setup_users(&mut conn).await;
    let project = create_project(&mut conn, owner_user, "P", false, 86400, false)
        .await
        .unwrap();
    let record = Uuid::new_v4();

    let request = create_file_request(&mut conn, project, record, "original", other_key)
        .await
        .unwrap();
    let found: FileRequestRow = find_file_request(&mut conn, request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.status, "pending");
    assert_eq!(found.requested_by_key_id, other_key);
    assert_eq!(found.file_kind, "original");
    assert!(found.ready_at.is_none());

    // Pending requests are listed for syncing members.
    let pending = list_pending_file_requests(&mut conn, project)
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, request);

    // pending -> ready -> delivered; each transition happens once.
    assert!(mark_file_request_ready(&mut conn, request).await.unwrap());
    assert!(!mark_file_request_ready(&mut conn, request).await.unwrap());
    assert!(
        list_pending_file_requests(&mut conn, project)
            .await
            .unwrap()
            .is_empty()
    );
    let ready = find_file_request(&mut conn, request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, "ready");
    assert!(ready.ready_at.is_some());

    assert!(
        mark_file_request_delivered(&mut conn, request)
            .await
            .unwrap()
    );
    assert!(
        !mark_file_request_delivered(&mut conn, request)
            .await
            .unwrap()
    );
    let delivered = find_file_request(&mut conn, request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(delivered.status, "delivered");
    assert!(delivered.delivered_at.is_some());

    // A delivered request cannot be cancelled or re-readied.
    assert!(!cancel_file_request(&mut conn, request).await.unwrap());
    assert!(!mark_file_request_ready(&mut conn, request).await.unwrap());

    // A pending request can be cancelled (requester or owner action).
    let second = create_file_request(&mut conn, project, record, "rendition", owner_key)
        .await
        .unwrap();
    assert!(cancel_file_request(&mut conn, second).await.unwrap());
    assert!(!cancel_file_request(&mut conn, second).await.unwrap());
    assert_eq!(
        find_file_request(&mut conn, second)
            .await
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn display_name_roundtrip(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();

    // New users start with an empty display name.
    assert_eq!(
        find_user_display_name(&mut conn, user)
            .await
            .unwrap()
            .unwrap(),
        ""
    );
    assert!(
        set_user_display_name(&mut conn, user, "Henri")
            .await
            .unwrap()
    );
    assert_eq!(
        find_user_display_name(&mut conn, user)
            .await
            .unwrap()
            .unwrap(),
        "Henri"
    );
    // Unknown users are not created by the update.
    assert!(
        !set_user_display_name(&mut conn, Uuid::new_v4(), "X")
            .await
            .unwrap()
    );
    assert!(
        find_user_display_name(&mut conn, Uuid::new_v4())
            .await
            .unwrap()
            .is_none()
    );
}
