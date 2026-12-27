//! Integration tests for the M3 lifecycle schema and queries, against a real
//! PostgreSQL (dev container or CI service; `DATABASE_URL` must be set).
//! Test helpers panic on failure by design; production code bans unwrap
//! (clippy.toml's allow-unwrap-in-tests only covers #[test] fns, not helpers).
#![allow(clippy::unwrap_used)]

use chrono::{Duration, Utc};
use lumenark_hub_db::{
    add_comment, count_share_contributions, create_collection, create_guest_session, create_photo,
    create_share, create_user, find_color_tag, find_comment, find_guest_session_by_name,
    find_guest_session_by_secret, find_photo, find_rating, list_comments, list_moderation_comments,
    list_moderation_ratings, remove_photo, set_color_tag_hidden, set_comment_tombstone,
    set_rating_hidden, update_comment_body, update_share, upsert_color_tag, upsert_rating,
};
use sqlx::PgPool;
use uuid::Uuid;

/// Set up user + collection + photo + share; returns (user, collection, photo, share).
async fn setup(conn: &mut sqlx::PgConnection) -> (Uuid, Uuid, Uuid, Uuid) {
    let user = create_user(conn).await.unwrap();
    let collection = create_collection(conn, user, "C").await.unwrap();
    let photo = create_photo(conn, collection, "P", "", None, &serde_json::json!({}))
        .await
        .unwrap();
    let share = create_share(
        conn,
        collection,
        &[7u8; 32],
        "comment+rate",
        Utc::now() + Duration::days(7),
        false,
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    (user, collection, photo, share)
}

#[sqlx::test(migrations = "./migrations")]
async fn guest_session_issue_find_and_rotate(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (_user, _collection, _photo, share) = setup(&mut conn).await;
    let expires = Utc::now() + Duration::days(7);

    let session = create_guest_session(&mut conn, share, "Ann", &[1u8; 32], expires)
        .await
        .unwrap();
    let found = find_guest_session_by_secret(&mut conn, share, &[1u8; 32])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, session);
    assert_eq!(found.author_name, "Ann");
    assert!(
        find_guest_session_by_secret(&mut conn, share, &[2u8; 32])
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        find_guest_session_by_name(&mut conn, share, "Ann")
            .await
            .unwrap()
            .unwrap()
            .id,
        session
    );

    // Re-issuing rotates the secret: the old one stops working.
    create_guest_session(&mut conn, share, "Ann", &[3u8; 32], expires)
        .await
        .unwrap();
    assert!(
        find_guest_session_by_secret(&mut conn, share, &[1u8; 32])
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        find_guest_session_by_secret(&mut conn, share, &[3u8; 32])
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comment_edit_and_tombstone_queries(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (_user, _collection, photo, share) = setup(&mut conn).await;

    let comment = add_comment(&mut conn, share, photo, "Ann", "first")
        .await
        .unwrap();
    let found = find_comment(&mut conn, comment).await.unwrap().unwrap();
    assert_eq!(found.revision, 1);
    assert!(!found.tombstone);

    // Edit increments the revision and keeps the author.
    assert!(
        update_comment_body(&mut conn, comment, "edited")
            .await
            .unwrap()
    );
    let edited = find_comment(&mut conn, comment).await.unwrap().unwrap();
    assert_eq!(edited.body, "edited");
    assert_eq!(edited.revision, 2);
    assert_eq!(edited.author_name, "Ann");

    // Tombstone hides it from the gallery thread but not from moderation.
    assert!(
        set_comment_tombstone(&mut conn, comment, true)
            .await
            .unwrap()
    );
    assert!(
        list_comments(&mut conn, share, photo)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        list_moderation_comments(&mut conn, share)
            .await
            .unwrap()
            .len(),
        1
    );
    // Editing a tombstoned comment fails.
    assert!(
        !update_comment_body(&mut conn, comment, "nope")
            .await
            .unwrap()
    );
    // Un-tombstone restores it.
    assert!(
        set_comment_tombstone(&mut conn, comment, false)
            .await
            .unwrap()
    );
    assert_eq!(
        list_comments(&mut conn, share, photo).await.unwrap().len(),
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn rating_and_tag_moderation_queries(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (_user, _collection, photo, share) = setup(&mut conn).await;

    upsert_rating(&mut conn, share, photo, "Ann", 4)
        .await
        .unwrap();
    upsert_color_tag(&mut conn, share, photo, "Ann", "blue")
        .await
        .unwrap();

    let ratings = list_moderation_ratings(&mut conn, share).await.unwrap();
    assert_eq!(ratings.len(), 1);
    assert!(!ratings[0].hidden);
    let rating_id = ratings[0].id;
    assert_eq!(
        find_rating(&mut conn, rating_id)
            .await
            .unwrap()
            .unwrap()
            .value,
        4
    );

    let tags = lumenark_hub_db::list_moderation_color_tags(&mut conn, share)
        .await
        .unwrap();
    assert_eq!(tags.len(), 1);
    let tag_id = tags[0].id;
    assert_eq!(
        find_color_tag(&mut conn, tag_id)
            .await
            .unwrap()
            .unwrap()
            .color,
        "blue"
    );

    // Hide them: moderation lists still show them, counts exclude them.
    assert!(set_rating_hidden(&mut conn, rating_id, true).await.unwrap());
    assert!(set_color_tag_hidden(&mut conn, tag_id, true).await.unwrap());
    assert!(
        find_rating(&mut conn, rating_id)
            .await
            .unwrap()
            .unwrap()
            .hidden
    );
    assert!(
        find_color_tag(&mut conn, tag_id)
            .await
            .unwrap()
            .unwrap()
            .hidden
    );
    assert_eq!(
        list_moderation_ratings(&mut conn, share)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn contribution_counts_exclude_hidden(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (_user, _collection, photo, share) = setup(&mut conn).await;

    let comment = add_comment(&mut conn, share, photo, "Ann", "hi")
        .await
        .unwrap();
    upsert_rating(&mut conn, share, photo, "Ann", 5)
        .await
        .unwrap();
    upsert_color_tag(&mut conn, share, photo, "Ann", "red")
        .await
        .unwrap();

    let counts = count_share_contributions(&mut conn, share).await.unwrap();
    assert_eq!(
        (counts.comments, counts.ratings, counts.color_tags),
        (1, 1, 1)
    );

    set_comment_tombstone(&mut conn, comment, true)
        .await
        .unwrap();
    let ratings = list_moderation_ratings(&mut conn, share).await.unwrap();
    set_rating_hidden(&mut conn, ratings[0].id, true)
        .await
        .unwrap();

    let counts = count_share_contributions(&mut conn, share).await.unwrap();
    assert_eq!(
        (counts.comments, counts.ratings, counts.color_tags),
        (0, 0, 1)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn share_update_keeps_unset_fields(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (_user, _collection, _photo, share) = setup(&mut conn).await;
    let before = lumenark_hub_db::find_share(&mut conn, share)
        .await
        .unwrap()
        .unwrap();

    // Tier only: expiration unchanged.
    assert!(
        update_share(&mut conn, share, Some("read"), None)
            .await
            .unwrap()
    );
    let after = lumenark_hub_db::find_share(&mut conn, share)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.tier, "read");
    assert_eq!(after.expires_at, before.expires_at);

    // Expiration only: tier unchanged.
    let new_expiry = Utc::now() + Duration::days(30);
    assert!(
        update_share(&mut conn, share, None, Some(new_expiry))
            .await
            .unwrap()
    );
    let after = lumenark_hub_db::find_share(&mut conn, share)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.tier, "read");
    // Postgres timestamptz stores microseconds; compare at that precision.
    assert_eq!(
        after.expires_at.timestamp_micros(),
        new_expiry.timestamp_micros()
    );

    // Unknown share updates nothing.
    assert!(
        !update_share(&mut conn, Uuid::new_v4(), Some("read"), None)
            .await
            .unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn photo_soft_remove_is_idempotent(pool: PgPool) {
    let mut conn = pool.acquire().await.unwrap();
    let (_user, _collection, photo, _share) = setup(&mut conn).await;

    assert!(
        find_photo(&mut conn, photo)
            .await
            .unwrap()
            .unwrap()
            .removed_at
            .is_none()
    );
    assert!(remove_photo(&mut conn, photo).await.unwrap());
    assert!(
        find_photo(&mut conn, photo)
            .await
            .unwrap()
            .unwrap()
            .removed_at
            .is_some()
    );
    // Second removal changes nothing.
    assert!(!remove_photo(&mut conn, photo).await.unwrap());
}
