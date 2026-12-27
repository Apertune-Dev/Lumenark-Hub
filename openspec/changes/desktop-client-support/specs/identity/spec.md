# Identity Spec Delta — Desktop Client Support

Delta for the `identity` domain. On archive, ADDED requirements merge into and
MODIFIED requirements replace text in
[`openspec/specs/identity/spec.md`](../../../../specs/identity/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## ADDED Requirements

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

## MODIFIED Requirements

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
