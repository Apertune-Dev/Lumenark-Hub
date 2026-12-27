# Identity Spec

## Purpose

Lightweight, key-based identity: no accounts or passwords. Lumenark applications
authenticate with a per-instance randomly generated API key (bearer credential, ADR-012);
guests contribute under a display name that is attribution, not proof of identity.

## Requirements

### Requirement: API Key Generation

Each Lumenark app instance SHALL generate a random API key with at least 128 bits of
entropy on first run and store it in the device's local secure storage. The key SHALL
be the user's identity on a Hub.

#### Scenario: First run of the app
- **WHEN** a Lumenark app instance runs for the first time
- **THEN** a new random API key SHALL be generated and stored in the device's local
  secure storage
- **THEN** the Hub SHALL NOT store the plaintext key — only its SHA-256 hash

### Requirement: Owner Enrollment

The first key registered on a Hub SHALL become the owner key. Registration SHALL
transmit the client-generated key to the Hub — over a TLS-secured connection when the
Hub is remote (platform spec, TLS for Remote Connections) — and the Hub SHALL store only
the key's SHA-256 hash.

#### Scenario: First key on a fresh Hub
- **WHEN** a Hub with no registered keys receives its first key registration
- **THEN** that key SHALL become the owner key with full owner capabilities
- **THEN** only the key's hash SHALL be persisted

#### Scenario: Second enrollment attempt
- **WHEN** a Hub that already has an owner key receives an unpaired key registration
- **WHEN** the registration is not authorized by an existing owner key
- **THEN** the registration SHALL be rejected

### Requirement: Device Pairing

Additional device keys SHALL be paired and authorized by an existing key of the same
user, for example via a pairing code shown in the Lumenark UI. The paired key SHALL
belong to the code creator's user and SHALL carry exactly that user's capabilities —
owner capabilities only when the creator is the Hub owner.

#### Scenario: Pair a second device
- **WHEN** a user starts pairing on a Hub-connected device and enters the pairing
  code on the new device (or vice versa)
- **THEN** the new device key SHALL be registered with the same user identity
- **THEN** both devices SHALL have the same capabilities as that user

#### Scenario: Non-owner pairs a device
- **WHEN** a non-owner user pairs an additional computer
- **THEN** the new key SHALL NOT gain Hub owner capabilities

### Requirement: Request Authentication

All API requests from Lumenark apps SHALL be authenticated with the device's API key,
presented as an `Authorization: Bearer <key>` header (ADR-012). There SHALL be no
passwords, email addresses, or user accounts. The Hub SHALL verify the key by hashing
it and looking up the hash; the header format SHALL be fixed, documented, and versioned
in the API so that Lumenark apps and Hubs interoperate. Because a bearer key is
replayable if intercepted, authenticated remote connections SHALL be TLS-secured
(platform spec, TLS for Remote Connections).

#### Scenario: Authenticated request
- **WHEN** a Lumenark app calls an authenticated API endpoint
- **THEN** the request SHALL carry a valid `Authorization: Bearer` key whose hash
  matches a registered key
- **THEN** an invalid or missing key SHALL be rejected

#### Scenario: Key presented over an unencrypted remote connection
- **WHEN** a client presents an API key to a remote Hub over plain HTTP
- **THEN** the connection SHALL be refused or redirected to HTTPS (platform spec)

### Requirement: Key Revocation

The Hub SHALL support revoking a device key, effective immediately.

#### Scenario: Revoke a lost device
- **WHEN** the owner revokes a device key
- **THEN** all further requests presenting that key SHALL be rejected immediately
- **THEN** changes already made by that key SHALL remain attributed to it in the audit log

### Requirement: Guest Display Names

Guests SHALL NOT receive device keys. Before a guest's first contribution (comment,
rating, or color tag), the web interface SHALL ask for a display name, which SHALL be
stored as attribution on each contribution.

#### Scenario: First contribution
- **WHEN** a guest without a stored display name attempts to comment, rate, or color-tag
- **THEN** the web interface SHALL ask for a display name before accepting the contribution
- **THEN** the contribution SHALL be stored with that display name as author

#### Scenario: Display name is not identity
- **WHEN** the UI shows a guest's display name
- **THEN** it SHALL be presented as attribution only, not as a verified identity or login

### Requirement: Pairing Code Security

Pairing codes SHALL be single-use, short-lived, and have sufficient entropy to resist
guessing. Failed pairing attempts SHALL be rate-limited.

#### Scenario: Repeated wrong codes
- **WHEN** an incorrect pairing code is entered repeatedly
- **THEN** further attempts SHALL be rate-limited
- **THEN** a used or expired code SHALL NOT be accepted

### Requirement: Owner Key Recovery

The Hub SHALL provide a documented recovery flow for an owner who loses all device keys
(for example, a single-use recovery code generated at enrollment and stored offline).
Enrollment SHALL warn that losing all keys without a recovery code locks the owner out.

#### Scenario: Owner loses every key
- **WHEN** an owner has lost every paired device key
- **THEN** the recovery flow SHALL allow re-enrolling a new owner key after verifying the
  recovery code

### Requirement: Project Invitation Join

A person invited to a project SHALL be able to join the Hub with their own identity,
without holding any key beforehand. The Hub SHALL offer a public, rate-limited join
endpoint that accepts an invitation code together with a client-generated API key,
a device label, and a display name, and SHALL — in one transaction — validate the
code, create a new user and key, add the project membership with the invited role,
and write an audit entry. Invocation SHALL NOT require an existing key; the existing
redeem endpoint SHALL remain for clients that already hold one.

#### Scenario: Join with a valid code
- **WHEN** a person submits a valid, unused, unexpired invitation code with a new
  API key, label, and display name
- **THEN** the Hub SHALL create their user and key, add them as a project member with
  the code's role, and return the key id and project id
- **AND** the invitation code SHALL be marked used

#### Scenario: Join with an invalid code
- **WHEN** the code is wrong, expired, or already used
- **THEN** the Hub SHALL reject the join and SHALL NOT create a user or key

#### Scenario: Two simultaneous joins with one code
- **WHEN** two join requests with the same code race
- **THEN** exactly one SHALL succeed and the other SHALL be rejected

#### Scenario: Joined user is isolated
- **WHEN** a user created by joining holds an active key
- **THEN** they SHALL NOT be able to access other projects, galleries, or the Hub's
  audit log, and SHALL NOT be able to pair with the Hub owner

### Requirement: Hub Owner Distinction

The Hub SHALL distinguish the Hub owner from other users. Exactly the first enrolled
user SHALL be the Hub owner; users created by joining SHALL NOT be. Owner-only
capabilities — creating projects, collections, and shares, and reading the audit
log — SHALL return `403 forbidden` for non-owner keys. Non-owner users MAY use
pairing, but only to pair additional computers with themselves.

#### Scenario: Non-owner attempts an owner action
- **WHEN** a non-owner key creates a project, collection, or share, or requests the
  audit log
- **THEN** the Hub SHALL reject the request with `403 forbidden`

#### Scenario: Non-owner pairs a second computer
- **WHEN** a non-owner user pairs another device
- **THEN** the new key SHALL belong to the same user and SHALL NOT gain owner
  capabilities

### Requirement: Recovery Code Rotation

Recovery SHALL NOT consume the recovery code permanently. A successful recovery SHALL
create and return a new recovery code in the same transaction, so recovering twice in
a row works. The Hub owner SHALL be able to replace the active recovery code on
demand through an owner-only endpoint. Recovery codes SHALL be stored hashed and
SHALL NOT be written to the audit log.

#### Scenario: Recover twice in a row
- **WHEN** an owner recovers with the current recovery code and later loses all keys
  again
- **THEN** the newly issued recovery code SHALL allow a second recovery

#### Scenario: Owner rotates the recovery code
- **WHEN** the Hub owner requests a new recovery code
- **THEN** the previous code SHALL be invalidated and the new code SHALL be returned
  once
- **AND** neither code SHALL appear in the audit log
