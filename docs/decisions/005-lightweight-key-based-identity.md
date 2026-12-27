# ADR-005: Lightweight key-based identity

- **Status:** Superseded by [ADR-012](012-bearer-api-key-authentication.md) (authentication mechanism only — ADR-012 lists which decisions remain in force)
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

Sharing and collaboration need to know who is acting, but accounts, passwords, and email
addresses conflict with Lumenark's local-first, privacy-respecting philosophy. Lumenark
already uses a local **Collaboration name** for comment attribution — a display name that
is "local attribution, not a login or proof of identity". Guests of a web gallery cannot be
expected to install anything or register anywhere.

## Decision

- Each **Lumenark app instance generates a cryptographic keypair** on first run. The
  private key never leaves the device; the **public key is the user's identity** on a Hub.
- There are **no passwords, no email addresses, and no user accounts**. API requests are
  authenticated by signing with the device key.
- The **first key registered on a Hub becomes the owner key**. Additional devices are
  **paired** by an existing owner key (e.g. a pairing code shown in the Lumenark UI).
- The Hub supports **revoking** a device key, effective immediately.
- **Guests receive no keys.** Before a guest's first contribution (comment, rating, color
  tag), the web interface asks for a **display name**, stored as attribution on each
  contribution — the same semantics as Lumenark's Collaboration name: attribution, not
  proof of identity.

## Consequences

- Onboarding is key-pairing, not registration; losing a private key means losing that
  device's identity (pairing a new device requires an existing owner key, so owners should
  keep at least two paired devices or a documented recovery flow — recovery flow design is
  part of M1).
- Attribution of guest contributions is honest-but-unverified; UIs must present display
  names as such (PRIV-03).
- Key type and signature scheme (e.g. Ed25519) are fixed in the M1 design change, not here.
