//! Integration tests for the M5 resolution column and project audit query,
//! against a real PostgreSQL (dev container or CI service; `DATABASE_URL`
//! must be set). Test helpers panic on failure by design.
#![allow(clippy::unwrap_used)]

use lumenark_hub_db::{
    NewProjectChange, add_device_key_with_hash, create_project, create_user, insert_project_change,
    list_project_audit, list_project_changes_since, record_audit, record_audit_with_details,
};
use sqlx::PgPool;
use uuid::Uuid;

fn change(project_id: Uuid, author_key_id: Uuid, resolution: Option<&str>) -> NewProjectChange {
    NewProjectChange {
        id: Uuid::new_v4(),
        project_id,
        record_id: Uuid::new_v4(),
        record_type: "metadata_field".to_string(),
        field: Some("caption".to_string()),
        revision: 1,
        author_key_id,
        author_display_name: "Ann".to_string(),
        client_timestamp: chrono::Utc::now(),
        schema_version: 1,
        payload: serde_json::json!({"value": "x"}),
        tombstone: false,
        resolution: resolution.map(str::to_string),
        delete_files: false,
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn resolution_column_roundtrip(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();
    let key = add_device_key_with_hash(&mut conn, user, &[1u8; 32], "k", "bearer-v1")
        .await
        .unwrap();
    let project = create_project(&mut conn, user, "P", false, 86400, false)
        .await
        .unwrap();

    // Ordinary change: resolution NULL.
    let ordinary = change(project, key, None);
    insert_project_change(&mut conn, &ordinary).await.unwrap();
    // Resolution change: marker stored.
    let marked = change(project, key, Some("overwrite"));
    insert_project_change(&mut conn, &marked).await.unwrap();

    let rows = list_project_changes_since(&mut conn, project, 0, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].resolution, None);
    assert_eq!(rows[1].resolution.as_deref(), Some("overwrite"));
}

#[sqlx::test(migrations = "./migrations")]
async fn project_audit_filters_by_target_or_details(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();
    let key = add_device_key_with_hash(&mut conn, user, &[2u8; 32], "k", "bearer-v1")
        .await
        .unwrap();
    let project = create_project(&mut conn, user, "P", false, 86400, false)
        .await
        .unwrap();
    let other_project = create_project(&mut conn, user, "Q", false, 86400, false)
        .await
        .unwrap();

    // Row targeted at the project (M4-style project actions).
    record_audit(&mut conn, Some(key), "project.update", Some(project))
        .await
        .unwrap();
    // Row with project_id in details but a different target (M5 conflict
    // entries carry both; this exercises the details branch alone).
    let details = serde_json::json!({
        "project_id": project,
        "record_id": Uuid::new_v4(),
        "outcome": "overwrite",
    });
    record_audit_with_details(
        &mut conn,
        Some(key),
        "conflict.resolve",
        Some(Uuid::new_v4()),
        &details,
    )
    .await
    .unwrap();
    // Unrelated row: different project, no details.
    record_audit(&mut conn, Some(key), "project.update", Some(other_project))
        .await
        .unwrap();

    let rows = list_project_audit(&mut conn, project, 100).await.unwrap();
    assert_eq!(rows.len(), 2);
    // Newest first.
    assert_eq!(rows[0].action, "conflict.resolve");
    assert_eq!(
        rows[0].details.as_ref().unwrap()["outcome"]
            .as_str()
            .unwrap(),
        "overwrite"
    );
    assert_eq!(rows[1].action, "project.update");

    // Limit is respected.
    let limited = list_project_audit(&mut conn, project, 1).await.unwrap();
    assert_eq!(limited.len(), 1);

    // The other project sees only its own row.
    let other_rows = list_project_audit(&mut conn, other_project, 100)
        .await
        .unwrap();
    assert_eq!(other_rows.len(), 1);
    assert_eq!(other_rows[0].action, "project.update");
}
