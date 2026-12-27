# ADR-012: Bearer API key authentication

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-27
- **Supersedes:** the request-signing mechanism of [ADR-005](005-lightweight-key-based-identity.md)

## Context

ADR-005 established lightweight key-based identity: no accounts or passwords, each
Lumenark app instance generates its own key, and API requests are authenticated with
that key. M1 implemented the mechanism as ed25519-v1 request signing: the app generates
a keypair, the private key never leaves the device, and every request carries a
signature over method + path + timestamp + nonce + body hash.

The owner decided on 2026-12-27 that the client application shall instead generate a
randomly generated **API key** that authenticates to the Hub when present, and that
authentication and traffic shall be encrypted. A bearer key is simpler to integrate on
the Lumenark side (one secret, one header, no canonical-string construction) at the cost
of the credential traveling with each request — which is acceptable because transport
encryption is mandatory for remote connections (below).

## Decision

1. **Client-generated bearer API key.** Each Lumenark app instance SHALL generate a
   random API key with at least 128 bits of entropy on first run and store it in the
   device's local secure storage. There are still no passwords, email addresses, or user
   accounts.
2. **Bearer authentication.** Authenticated API requests SHALL carry the key in an
   `Authorization: Bearer <key>` header. The Hub SHALL verify the key by hashing it and
   looking up the hash; invalid or missing keys SHALL be rejected. The header format
   SHALL be fixed, documented, and versioned in the API.
3. **Hash-only storage.** The Hub SHALL store API keys only as SHA-256 hashes (the same
   pattern as share tokens); plaintext keys SHALL NOT be logged or persisted.
4. **TLS for remote connections.** Because a bearer key is replayable by anyone who
   intercepts it, the platform spec's TLS requirement applies with full force:
   non-localhost connections SHALL be TLS-secured (reverse proxy with automatic
   certificates, M6), so keys and traffic are encrypted in transit. Localhost
   development remains plain HTTP.
5. **What remains from ADR-005.** First key registered on a Hub becomes the owner key;
   additional devices are paired by an existing owner key (pairing code); the Hub
   supports immediate key revocation; guests receive no keys and contribute under
   display names; the owner recovery flow (single-use recovery code) is unchanged.
   Enrollment, pairing, and recovery transmit the client-generated key to the Hub
   (over TLS when the connection is remote).

## Consequences

- **Shipped M1–M3 code must be reworked** (tracked as a proposed M3.5 milestone in the
  roadmap): the ed25519-v1 auth middleware, the `X-Lumenark-*` signature headers, the
  CLI `sign` command, enrollment/pairing/recovery request shapes, and every
  signed-request test are replaced by bearer-key equivalents. `docs/api.md`'s
  authentication section is rewritten with that change.
- Device public keys, keypairs, and the ed25519 dependency leave the identity model;
  key lookup moves to a hash index.
- Security posture on remote connections now depends on TLS being correctly deployed
  (M6 guides); on localhost the bearer key transits loopback in plaintext, accepted for
  development.
- Guest gallery traffic is unaffected (link tokens, no device keys).
