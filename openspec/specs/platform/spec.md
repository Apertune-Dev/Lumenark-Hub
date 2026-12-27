# Platform Spec

## Purpose

Licensing, tech stack, deployment modes, and API versioning for the self-hosted Hub.

## Requirements

### Requirement: Apache-2.0 License

The project SHALL be licensed under the Apache License 2.0, the same license as Lumenark,
and SHALL only accept dependencies compatible with Apache-2.0 redistribution and
commercial use.

#### Scenario: Add a dependency
- **WHEN** a change introduces a new dependency or bundled asset
- **THEN** its license SHALL be recorded in `docs/dependencies.md` with attribution and
  obligations before the change is merged
- **THEN** copyleft licenses (GPL, AGPL, SSPL) SHALL be rejected

#### Scenario: Release a distribution
- **WHEN** a podman image or bare-metal archive is released
- **THEN** it SHALL include the generated `NOTICE` file with all upstream attributions

### Requirement: Rust Backend

The Hub backend SHALL be written in Rust, using tokio for async work, matching the
Lumenark ecosystem.

#### Scenario: Implement a server feature
- **WHEN** a change implements server-side behavior
- **THEN** it SHALL be implemented in Rust within the Hub backend
- **THEN** it SHALL NOT introduce a second backend language

### Requirement: PostgreSQL Storage

The Hub SHALL store server-side state (users and keys, shares, projects, photos, change
log, sync cursors, audit log) in PostgreSQL.

#### Scenario: Start the Hub for the first time
- **WHEN** the Hub starts against an empty PostgreSQL database
- **THEN** it SHALL apply all schema migrations before serving requests

#### Scenario: Older or newer schema
- **WHEN** the database schema version does not match the Hub version
- **THEN** the Hub SHALL apply pending migrations, or refuse to start with a clear error
  if the database is newer than supported

### Requirement: Self-Hosted Deployment Modes

The Hub SHALL support two installation modes: a podman container (with a compose or
Quadlet setup that includes PostgreSQL) and a bare-metal installation with PostgreSQL
installed as a requirement.

#### Scenario: Run as a container
- **WHEN** an operator deploys the published podman image with the provided compose or
  Quadlet files
- **THEN** the Hub and PostgreSQL SHALL start and the gallery SHALL be reachable

#### Scenario: Install bare metal
- **WHEN** an operator installs the Hub binary and PostgreSQL directly on a host
- **THEN** the provided service unit SHALL run the Hub, and the documentation SHALL list
  every required software component

### Requirement: TLS for Remote Connections

The Hub SHALL require TLS for all non-localhost connections, and the deployment
documentation SHALL include reverse-proxy examples with automatic certificates.

#### Scenario: Connect over an unencrypted remote connection
- **WHEN** a client or guest browser reaches the Hub over plain HTTP from a non-localhost
  address
- **THEN** the connection SHALL be refused or redirected to HTTPS

### Requirement: Versioned API

The Hub API SHALL be versioned, and each Lumenark app release SHALL document which Hub
releases it supports.

#### Scenario: Incompatible versions
- **WHEN** a Lumenark app connects to a Hub with an unsupported API version
- **THEN** the Hub SHALL report the version mismatch clearly instead of failing unpredictably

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

### Requirement: No Telemetry by Default

The Hub SHALL NOT collect or transmit telemetry unless the operator explicitly enables it.

#### Scenario: Default installation
- **WHEN** an operator installs the Hub with default settings
- **THEN** no usage data SHALL leave the server

### Requirement: Backup and Restore Documentation

The documentation SHALL describe PostgreSQL backup and restore procedures, including how
to verify a restore.

#### Scenario: Operator needs to restore
- **WHEN** an operator follows the documented restore procedure
- **THEN** the Hub SHALL start and serve the restored state consistently
