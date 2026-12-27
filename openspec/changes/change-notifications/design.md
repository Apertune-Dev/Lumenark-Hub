# Change Notifications — Design

Hub-side technical design for the server-initiated notification channel. Numbers refer
to proposal sections; open points are listed in the proposal.

## 1. Semantics: hints, not data

The channel carries **hints only**. An event means "project P has new changes at head
seq N" — never the changes themselves. The client responds by pulling
(`GET /api/v1/projects/{id}/changes?since=<cursor>`), exactly as it does today.

Consequences:

- The change log remains the single source of truth; idempotent push, cursors, conflict
  detection, and resolution (M4/M5) are untouched.
- A lost or delayed hint costs nothing: the next regular pull retrieves everything.
  Notifications MUST NOT be required for correctness (delta spec scenario).
- No change payloads on the channel means no new authorization surface for record
  contents — a client only ever learns *that* a project it already collaborates on
  changed, plus a sequence number.

## 2. Endpoint and transport

`GET /api/v1/events` — **Server-Sent Events** (open point 1: WebSocket alternative).

- One multiplexed stream per API key (open point 3): the client subscribes once and
  receives hints for every project the key collaborates on; each event names its
  project. Per-project streams would multiply connections and reconnect logic for no
  benefit at self-hosted scale.
- Authenticated with the existing bearer middleware (`Authorization: Bearer <api_key>`);
  the key id is resolved exactly as for REST requests. Native Lumenark clients can set
  the header; browser `EventSource` cannot (open point 4 — deferred).
- The existing `require_tls` middleware applies unchanged: non-loopback plain-HTTP
  peers are refused with 426 before the stream opens.
- Additive API change per `docs/versioning.md`: new endpoint, no version bump.

### Event format

```
event: head
data: {"project_id":"<uuid>","seq":<n>}

event: changes
data: {"project_id":"<uuid>","seq":<n>}
```

- `head` — sent once per joined project immediately after the stream opens: the
  current head seq of that project's change log. A reconnecting client compares each
  `head.seq` with its stored cursor and pulls if behind — this covers hints missed
  while disconnected.
- `changes` — sent when a change record is appended to a project's log (push, or any
  other writer of the log). `seq` is the new head.
- Heartbeat: SSE comment lines (`: ping`) every ~15–25 s so proxies and NAT state
  tables do not drop idle streams (design §5).

## 3. Authorization and membership filtering

- The Hub sends a hint for project P on a key's stream **only if that key is a
  collaborator of P** — checked at send time against the collaborators table, so
  removals take effect immediately (a removed collaborator's stream simply goes quiet
  for that project; consistent with M4's uniform non-disclosure).
- Non-collaborators never receive project ids or seqs they are not entitled to; there
  is no "project exists" oracle on the channel.
- Enrollment/pairing/revocation are unchanged; a revoked key's stream is closed at the
  next event or heartbeat write failure.

## 4. Broadcast mechanics

- The push path (and any future writer of `project_changes`) publishes the new head seq
  to an in-process broadcast hub (tokio `broadcast` channel per project, or a single
  channel with project-tagged messages — implementation choice at apply time).
- Each open stream task forwards matching events to its SSE response. Self-hosted
  scale assumption: dozens of concurrent streams, not thousands; no cross-process
  pub/sub (single Hub process per database).
- Concurrent streams per API key are capped (default 4, open point 5; configurable via
  env) to bound resources; excess connection attempts get 429.

## 5. Connection lifecycle

- **Heartbeats** (`: ping` comments, ~15–25 s) keep intermediaries from timing out idle
  streams.
- **Reconnect:** clients reconnect with jittered backoff; on reconnect the `head`
  events re-sync cursors (design §2). SSE auto-reconnect semantics (Last-Event-ID) are
  a client convenience, not a correctness mechanism.
- **Rate limiting:** the stream is one long-lived request — exempt from the per-minute
  request limiter, bounded instead by the per-key stream cap (design §4).
- **Deployment:** nginx requires `proxy_buffering off;` (and a raised
  `proxy_read_timeout`) for the events location, otherwise hints buffer until the
  proxy's buffer fills; Caddy flushes immediately. Documented in `docs/deployment.md`
  at apply time. Container/Quadlet topologies are unaffected (the proxy terminates
  TLS either way).

## 6. Security notes

- Hints disclose only project ids the key already collaborates on and sequence
  numbers — no record contents, no author identities beyond what pull already reveals.
- The stream inherits bearer auth, TLS enforcement, and audit posture; opening a stream
  is audit-logged (`events.connect` / `events.disconnect`) so operators can see
  long-lived connections.
- No new runtime dependencies: SSE is built into axum (`axum::response::sse`); the
  broadcast hub uses tokio primitives already in the dependency tree. NOTICE is
  regenerated if the dependency tree changes (it should not).

## 7. Testing strategy (apply phase)

- Collaborator receives a `changes` hint after another client's push; non-collaborator
  receives nothing for that project.
- On-connect `head` seq matches the log head; a client behind its cursor can detect it.
- Heartbeat comments arrive on an idle stream.
- Stream cap: the 5th concurrent stream for one key is refused with 429.
- Revoked key / removed collaborator stops receiving hints.
- Existing pull tests unchanged (pull behavior identical with the feature present).
- Live smoke: `curl -N` with a bearer key observes a hint pushed by a second client.
