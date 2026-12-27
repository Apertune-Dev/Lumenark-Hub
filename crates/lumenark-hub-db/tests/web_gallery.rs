//! Integration tests for the M2 web-gallery schema and queries, run against
//! a real PostgreSQL (dev container or the CI service; `DATABASE_URL` must
//! be set). Each `#[sqlx::test]` gets a fresh migrated database.

use chrono::{Duration, Utc};
use lumenark_hub_db::{
    create_collection, create_photo, create_share, create_user, find_collection, find_photo,
    find_rendition, find_share_by_token_hash, list_photos, list_shares, revoke_share,
    upsert_rendition,
};
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn collection_photo_rendition_flow(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();

    let collection = create_collection(&mut conn, user, "Trips").await.unwrap();
    let found = find_collection(&mut conn, collection)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.name, "Trips");
    assert_eq!(found.owner_user_id, user);

    let photo = create_photo(
        &mut conn,
        collection,
        "Sunset",
        "Over the bay",
        None,
        &serde_json::json!({"iso": 100}),
    )
    .await
    .unwrap();
    let found_photo = find_photo(&mut conn, photo).await.unwrap().unwrap();
    assert_eq!(found_photo.title, "Sunset");
    assert_eq!(found_photo.metadata, serde_json::json!({"iso": 100}));

    let photos = list_photos(&mut conn, collection).await.unwrap();
    assert_eq!(photos.len(), 1);
    assert_eq!(photos[0].id, photo);

    // Upsert inserts, then replaces on conflict (photo_id, format).
    let first = upsert_rendition(
        &mut conn,
        photo,
        "webp",
        2048,
        1365,
        100,
        &"ab".repeat(32),
        "renditions/old.webp",
    )
    .await
    .unwrap();
    let second = upsert_rendition(
        &mut conn,
        photo,
        "webp",
        1024,
        683,
        50,
        &"cd".repeat(32),
        "renditions/new.webp",
    )
    .await
    .unwrap();
    assert_eq!(first, second);

    let rendition = find_rendition(&mut conn, photo, "webp")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rendition.width, 1024);
    assert_eq!(rendition.byte_size, 50);
    assert_eq!(rendition.storage_key, "renditions/new.webp");
    assert!(
        find_rendition(&mut conn, photo, "jpeg")
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn share_lifecycle(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();
    let collection = create_collection(&mut conn, user, "Client proof")
        .await
        .unwrap();

    let expires = Utc::now() + Duration::days(7);
    let token_hash = vec![7u8; 32];
    let share = create_share(
        &mut conn,
        collection,
        &token_hash,
        "comment",
        expires,
        false,
        &serde_json::json!({"fields": ["title"]}),
    )
    .await
    .unwrap();

    let found = find_share_by_token_hash(&mut conn, &token_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, share);
    assert_eq!(found.tier, "comment");
    assert!(!found.allow_location);
    assert_eq!(
        found.metadata_visibility,
        serde_json::json!({"fields": ["title"]})
    );
    assert!(found.revoked_at.is_none());

    let shares = list_shares(&mut conn, collection).await.unwrap();
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].id, share);

    assert!(revoke_share(&mut conn, share).await.unwrap());
    // Revoking twice updates nothing.
    assert!(!revoke_share(&mut conn, share).await.unwrap());
    let revoked = find_share_by_token_hash(&mut conn, &token_hash)
        .await
        .unwrap()
        .unwrap();
    assert!(revoked.revoked_at.is_some());

    // Unknown token hash finds nothing.
    assert!(
        find_share_by_token_hash(&mut conn, &[8u8; 32])
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn invalid_share_tier_is_rejected(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();
    let collection = create_collection(&mut conn, user, "C").await.unwrap();

    let err = create_share(
        &mut conn,
        collection,
        &[1u8; 32],
        "admin",
        Utc::now(),
        false,
        &serde_json::json!({}),
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err}").contains("check constraint"),
        "expected a check-constraint violation, got: {err}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn invalid_rendition_format_is_rejected(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let user = create_user(&mut conn).await.unwrap();
    let collection = create_collection(&mut conn, user, "C").await.unwrap();
    let photo = create_photo(&mut conn, collection, "", "", None, &serde_json::json!({}))
        .await
        .unwrap();

    let err = upsert_rendition(&mut conn, photo, "png", 10, 10, 1, "ab", "k")
        .await
        .unwrap_err();
    assert!(
        format!("{err}").contains("check constraint"),
        "expected a check-constraint violation, got: {err}"
    );
}
