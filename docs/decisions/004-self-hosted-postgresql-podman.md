# ADR-004: Self-hosted server, podman container or bare metal with PostgreSQL

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

The Hub stores shared project state, web-sized renditions, and the sync change log, and
serves both Lumenark apps and guest browsers. Users asked for a self-hosted server that can
run as a podman container or be installed directly with its required software (PostgreSQL)
— no central cloud service.

## Decision

- The Hub is **self-hosted**: it runs on the owner's hardware (home server, NAS, VPS).
- Two installation modes are supported and documented:
  1. **podman container** — published image plus compose/Quadlet setup running Hub and
     PostgreSQL together;
  2. **bare metal** — Hub binary installed directly, with PostgreSQL installed as a
     requirement, plus service units (systemd/Launchd/Windows service).
- **PostgreSQL** is the server database. (Lumenark's desktop catalog remains SQLite; the
  Hub's server-side state uses PostgreSQL.)
- TLS is required for all non-localhost connections; deployment docs include
  reverse-proxy examples with automatic certificates.

## Consequences

- No hosted/cloud offering is provided by the project; operators are responsible for
  backups, updates, and TLS certificates (docs must explain all three).
- PostgreSQL backup/restore procedures are part of the documentation (REL-02).
- Container and bare-metal releases must both carry the generated `NOTICE` file.
