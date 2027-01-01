# Platform Spec Delta — Default Stack Post-Quantum TLS

Delta for the `platform` domain. On archive, ADDED requirements merge into,
MODIFIED requirements replace text in, and REMOVED requirements are deleted
from [`openspec/specs/platform/spec.md`](../../../../specs/platform/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## MODIFIED Requirements

### Requirement: Self-Hosted Deployment Modes

The Hub SHALL support two installation modes: a podman container (with a compose or
Quadlet setup that includes PostgreSQL and the bundled TLS-terminating proxy) and a
bare-metal installation with PostgreSQL installed as a requirement.

#### Scenario: Run as a container
- **WHEN** an operator deploys the published podman image with the provided compose or
  Quadlet files
- **THEN** the Hub, PostgreSQL, and the bundled TLS-terminating proxy SHALL start and
  the gallery SHALL be reachable over HTTPS

#### Scenario: Install bare metal
- **WHEN** an operator installs the Hub binary and PostgreSQL directly on a host
- **THEN** the provided service unit SHALL run the Hub, and the documentation SHALL
  list every required software component
- **AND** the documentation SHALL state that TLS termination and certificate choices
  are the operator's responsibility, with a post-quantum-capable proxy example

### Requirement: TLS for Remote Connections

The Hub SHALL require TLS for all non-localhost connections, and the deployment
documentation SHALL include reverse-proxy examples with automatic certificates. The
default container stack SHALL bundle the TLS-terminating reverse proxy (see
Post-Quantum Hybrid TLS in the Default Stack); operators who provide their own proxy,
certificates, or bare-metal installation SHALL be responsible for their own encryption
choices, and the documentation SHALL state this explicitly.

#### Scenario: Connect over an unencrypted remote connection
- **WHEN** a client or guest browser reaches the Hub over plain HTTP from a non-localhost
  address
- **THEN** the connection SHALL be refused or redirected to HTTPS

## ADDED Requirements

### Requirement: Post-Quantum Hybrid TLS in the Default Stack

The default container deployment (compose and Quadlet) SHALL terminate TLS at a
bundled reverse proxy that offers the hybrid post-quantum key exchange
**X25519MLKEM768** (ML-KEM-768 combined with X25519) as the preferred TLS 1.3 key
exchange, with classical key exchange as fallback. When the operator provides no
certificate, the proxy SHALL use a self-generated certificate. The Hub application
SHALL NOT terminate TLS itself (OQ-14). The default stack SHALL preserve the Hub's
peer-address enforcement (`HUB_REQUIRE_TLS=1`): under host networking on Linux,
loopback proxy traffic passes and direct connections show real peer addresses. A
documented bridge variant (Hub port unpublished, `HUB_REQUIRE_TLS=0`) SHALL exist for
hosts without host networking. Operators who run their own proxy, provide their own
certificates, or install bare metal SHALL be responsible for their own encryption
choices.

#### Scenario: Default stack without operator certificates
- **WHEN** an operator starts the provided compose or Quadlet stack without providing
  a certificate
- **THEN** TLS SHALL be terminated at the bundled proxy with a self-generated
  certificate
- **AND** the TLS handshake SHALL offer X25519MLKEM768 as a key exchange group

#### Scenario: Post-quantum client connects
- **WHEN** a client offering X25519MLKEM768 connects to the default stack
- **THEN** the handshake SHALL negotiate X25519MLKEM768

#### Scenario: Client without post-quantum support connects
- **WHEN** a client that does not offer ML-KEM connects to the default stack
- **THEN** the handshake SHALL succeed with a classical key exchange (fallback)
- **AND** the connection SHALL NOT be refused for lacking post-quantum support

#### Scenario: Direct remote plain HTTP to the Hub
- **WHEN** a client reaches the Hub directly over plain HTTP from a non-localhost
  address
- **THEN** the connection SHALL be refused: at TCP level when the Hub is bound to
  loopback (the default bind), with `426 tls_required` when the operator binds the
  Hub wider than loopback (peer-address enforcement preserved)

#### Scenario: Host without host networking
- **WHEN** the host platform does not support host networking (for example podman
  machine on macOS or Windows)
- **THEN** the documented bridge variant SHALL be used, with the Hub port unpublished
  and enforcement at the publishing boundary

#### Scenario: Operator provides their own setup
- **WHEN** an operator runs their own reverse proxy, provides their own certificates,
  or installs bare metal
- **THEN** encryption and certificate choices SHALL be the operator's responsibility
- **AND** the documentation SHALL state this explicitly
