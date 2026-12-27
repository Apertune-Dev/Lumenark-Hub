# Platform Spec Delta — Desktop Client Support

Delta for the `platform` domain. On archive, ADDED requirements merge into and
MODIFIED requirements replace text in
[`openspec/specs/platform/spec.md`](../../../../specs/platform/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## MODIFIED Requirements

### Requirement: Rate Limiting

Authentication, pairing, share, and join endpoints SHALL be rate-limited to resist
brute-force and abuse. Requests with a valid bearer key SHALL be limited per key
(configurable, default 600 requests per minute); requests without a valid key —
including failed authentication — SHALL be limited per peer IP (configurable,
default 10 requests per minute). The two SHALL use separate buckets, so failures
from an address SHALL NOT block valid keys from the same address. Forwarded-header
claims (`X-Forwarded-For`) SHALL be ignored; only the connection's peer address
SHALL be used. Every `429` response SHALL carry a `Retry-After` header in seconds.

#### Scenario: Repeated failed authentication
- **WHEN** a client fails authentication repeatedly from one address
- **THEN** further attempts from that address SHALL be temporarily blocked
- **AND** valid keys used from the same address SHALL NOT be blocked

#### Scenario: Valid key under load
- **WHEN** a client with a valid key makes many requests in a short time (for
  example 100 quick requests)
- **THEN** they SHALL pass within the key's limit

#### Scenario: Limit exceeded
- **WHEN** a bucket's limit is exceeded
- **THEN** the Hub SHALL respond `429` with a `Retry-After` header in seconds

### Requirement: Audit Log

Authenticated changes — including conflict resolutions and share management actions —
SHALL be recorded in an audit log with author and UTC timestamp, visible only to the
Hub owner. Non-owner keys SHALL receive `403 forbidden` when requesting the audit
log; the log SHALL NOT expose one user's activity to another user.

#### Scenario: Owner reviews the audit log
- **WHEN** the Hub owner opens the audit log
- **THEN** each authenticated change SHALL be listed with its author and timestamp

#### Scenario: Non-owner requests the audit log
- **WHEN** a key that is not the Hub owner requests the audit log
- **THEN** the Hub SHALL reject the request with `403 forbidden`
