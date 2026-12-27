-- M6 cleanup (OQ-18): auth_nonces has been unused since M3.5 replaced
-- ed25519 request signing with bearer API keys (ADR-012). Dropping in a
-- new migration per the project's append-only convention.
DROP TABLE auth_nonces;
