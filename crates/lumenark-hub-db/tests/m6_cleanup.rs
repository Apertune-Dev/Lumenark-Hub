//! M6 slice 1 (OQ-18, design §1b): migration 20261227000108_m6_cleanup.sql
//! drops the auth_nonces table, unused since M3.5 replaced ed25519 request
//! signing with bearer API keys (ADR-012).

use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn auth_nonces_table_is_dropped(pool: PgPool) {
    let present: Option<String> = sqlx::query_scalar("SELECT to_regclass('auth_nonces')::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        present.is_none(),
        "auth_nonces must not exist after migrations, got {present:?}"
    );
}
