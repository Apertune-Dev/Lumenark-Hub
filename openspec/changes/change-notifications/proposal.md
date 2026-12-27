# Change Notifications — Proposal

## Why

Collaboration sync (M4/M5) is pull-based: a client learns about another client's edits
only when it next pulls the change log. Even with both clients online, propagation
latency is bounded by the *receiving* client's sync interval — a client that syncs every
60 seconds sees edits up to 60 seconds late; one that syncs on app focus can be hours
late. The Hub currently has no way to tell a connected client that anything happened.

This change adds a **server-initiated notification channel**: when a change record is
appended to a project's log, the Hub sends a lightweight *hint* to that project's
connected collaborators, who then pull immediately. Polling remains the fallback and the
authoritative sync path — notifications are an acceleration, never a requirement for
correctness, so the offline-first model (sync spec: "Offline-First Local Writes") is
preserved.

## What Changes

- **New requirement in the `sync` spec** (delta in `specs/sync/spec.md`): Server Change
  Notifications — the Hub SHALL send change hints on an open notification stream, SHALL
  send the current head seq on connect, SHALL never notify non-collaborators, and SHALL
  keep pull behavior unchanged.
- **New endpoint** (design §2): `GET /api/v1/events` — one authenticated, multiplexed
  Server-Sent Events stream per API key, carrying hints only for projects the key
  collaborates on.
- **Hints, not data**: events carry the project id and the new head seq — never change
  payloads. Clients pull the actual records over the existing REST pull, so the change
  log stays authoritative and conflict detection (M4/M5) is untouched.

## Scope split

- **This repository (Hub):** the notification channel, its authorization, event format,
  and deployment documentation.
- **Lumenark repository (desktop client):** connecting the stream, pulling immediately
  on a hint, reconnect with backoff, and falling back to scheduled polling when the
  stream is unavailable. Specified in Lumenark's own OpenSpec process; this change
  defines the server contract the client builds against.

## Non-goals

- Live collaborative editing (Google-Docs-style simultaneous editing): concurrent
  same-field edits still produce conflicts that a human resolves (ADR-006).
- Sending change payloads over the channel.
- Gallery/share-guest events (comments, ratings arriving on share links) — a possible
  future event type, explicitly deferred.
- Guaranteed delivery: hints are best-effort; missed hints are recovered by the next
  regular pull.

## Open points (owner review before merge)

1. **Transport:** Server-Sent Events (recommended — one-directional is all that is
   needed, auto-reconnect, simple through proxies) vs WebSocket (bidirectional, more
   moving parts, no current need).
2. **Event scope:** change hints only (recommended) vs also file-request-ready and
   membership events now.
3. **Stream model:** one multiplexed stream per API key (recommended) vs one stream per
   project.
4. **Browser clients:** `EventSource` cannot set `Authorization` headers — native
   Lumenark clients can. If browser-based sync clients are ever planned, a token
   mechanism (query parameter or cookie) would be needed; deferred unless requested.
5. **Concurrent stream cap:** default 4 streams per API key (recommended) — confirm or
   name a value.
