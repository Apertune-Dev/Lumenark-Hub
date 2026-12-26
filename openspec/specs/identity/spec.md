# Identity Spec

## Purpose

Lightweight, key-based identity: no accounts or passwords. Lumenark applications
authenticate with a per-instance cryptographic keypair; guests contribute under a display
name that is attribution, not proof of identity.

## Requirements

### Requirement: Device Keypair Generation

Each Lumenark app instance SHALL generate a cryptographic keypair on first run. The
private key SHALL never leave the device; the public key SHALL be the user's identity on a
Hub.

#### Scenario: First run of the app
- **WHEN** a Lumenark app instance runs for the first time
- **THEN** a new keypair SHALL be generated and stored in the device's local secure storage
- **THEN** the private key SHALL NOT be transmitted to any server

### Requirement: Owner Enrollment

The first key registered on a Hub SHALL become the owner key.

#### Scenario: First key on a fresh Hub
- **WHEN** a Hub with no registered keys receives its first key registration
- **THEN** that key SHALL become the owner key with full owner capabilities

#### Scenario: Second enrollment attempt
- **WHEN** a Hub that already has an owner key receives an unpaired key registration
- **WHEN** the registration is not authorized by an existing owner key
- **THEN** the registration SHALL be rejected

### Requirement: Device Pairing

Additional device keys SHALL be paired and authorized by an existing owner key, for
example via a pairing code shown in the Lumenark UI.

#### Scenario: Pair a second device
- **WHEN** an owner starts pairing on the Hub-connected device and enters the pairing code
  on the new device (or vice versa)
- **THEN** the new device key SHALL be registered with the same owner identity
- **THEN** both devices SHALL have owner capabilities

### Requirement: Request Authentication

All API requests from Lumenark apps SHALL be authenticated with the device key (signed
requests or challenge-response). There SHALL be no passwords, email addresses, or user
accounts. The signature algorithm SHALL be fixed, documented, and versioned in the API so
that Lumenark apps and Hubs interoperate.

#### Scenario: Signed request
- **WHEN** a Lumenark app calls an authenticated API endpoint
- **THEN** the request SHALL carry a valid signature verifiable against the device's
  registered public key
- **THEN** an invalid or missing signature SHALL be rejected

#### Scenario: Algorithm mismatch
- **WHEN** a client uses an algorithm version the Hub does not support
- **THEN** the Hub SHALL report the mismatch clearly

### Requirement: Key Revocation

The Hub SHALL support revoking a device key, effective immediately.

#### Scenario: Revoke a lost device
- **WHEN** the owner revokes a device key
- **THEN** all further requests signed with that key SHALL be rejected immediately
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
