# Backup and Restore

Operating procedures for Lumenark Hub (platform spec "Backup and Restore
Documentation", REL-02; M6 slice 3). Two state stores must be backed up
together — the Hub is not consistent with only one of them:

1. **The PostgreSQL database** — users, keys (hashes only), collections,
   photos, shares, contributions, projects, the change log, audit entries.
2. **The data directory** (`HUB_DATA_DIR`, default `./var`) — `renditions/`
   (web-sized images) and `relay/` (store-and-forward file copies, M4).

## What to back up

| Store | What | Notes |
|---|---|---|
| Database | Full database dump | `pg_dump` custom format; includes schema + data + the `_sqlx_migrations` table, so a restore reports no pending migrations |
| Data directory | `renditions/`, `relay/` | `relay/` copies are transient (deleted after delivery) but backing them up avoids re-requests after a restore |
| Configuration | `HUB_*` environment | Record the env file (`hub.env` for packages, compose/Quadlet env) alongside the backups |

API keys, share tokens, and pairing/recovery codes are stored only as
SHA-256 hashes — a database restore does not expose plaintext secrets, and
backups must be protected accordingly (they are still sensitive: possession
of the data directory plus the database equals possession of the gallery).

## Backup procedure

### Bare metal

```bash
# 1. Database (custom format, compressed, one file per run)
pg_dump -h localhost -U hub -Fc lumenark_hub > backup-$(date +%F).dump

# 2. Data directory
tar -C "${HUB_DATA_DIR:-./var}" -czf backup-data-$(date +%F).tar.gz renditions relay

# 3. Configuration
cp /etc/lumenark-hub/hub.env backup-hub-env-$(date +%F).txt
```

Run these on a schedule (cron/systemd timer) and copy the results off-host.
`pg_dump` takes a consistent snapshot; the Hub may stay online during it.
For strict point-in-time consistency between the database and the data
directory, stop the Hub (`systemctl stop lumenark-hub`) before both steps
and start it after.

### Container (compose)

```bash
# 1. Database (run pg_dump inside the db container)
podman compose exec db pg_dump -U hub -Fc lumenark_hub > backup-$(date +%F).dump

# 2. Data directory (named volume)
podman run --rm -v <project>_hub-data:/data:ro -v "$PWD":/backup \
  docker.io/library/alpine tar -C /data -czf /backup/backup-data-$(date +%F).tar.gz renditions relay
```

### Container (Quadlet)

Equivalent commands with `systemctl --user` units: `podman exec
lumenark-hub-db pg_dump ...` for the database, and a one-shot
`podman run` mounting the data volume read-only for the archive step.

## Restore procedure

### Bare metal

```bash
# 1. Stop the Hub
systemctl stop lumenark-hub

# 2. Recreate the database and restore the dump
createdb -h localhost -U hub lumenark_hub
pg_restore -h localhost -U hub -d lumenark_hub --clean --if-exists backup-DATE.dump

# 3. Restore the data directory
tar -C "${HUB_DATA_DIR:-./var}" -xzf backup-data-DATE.tar.gz

# 4. Start the Hub; it runs any pending migrations automatically
systemctl start lumenark-hub
```

### Container (compose)

```bash
podman compose down
podman compose up -d db
# wait for the db healthcheck, then:
podman compose exec -T db pg_restore -U hub -d lumenark_hub --clean --if-exists < backup-DATE.dump
podman run --rm -v <project>_hub-data:/data -v "$PWD":/backup \
  docker.io/library/alpine tar -C /data -xzf /backup/backup-data-DATE.tar.gz
podman compose up -d
```

Restoring into an existing database with `--clean --if-exists` drops and
recreates the restored objects; restoring into a fresh `createdb` database
needs no flags. Never restore a dump into a database that is serving users.

## Verify a restore

After any restore, work through this checklist before handing the Hub back
to users (the platform spec's restore scenario: the Hub starts and serves
the restored state consistently):

1. **The Hub starts** and stays up: `systemctl status lumenark-hub` /
   `podman compose ps` — no restart loop.
2. **Migrations report no pending**: the startup log shows no new migration
   applied (the dump carried `_sqlx_migrations`); `GET /api/v1/health`
   returns `ok`.
3. **Row counts match** the pre-backup records: compare `users`,
   `collections`, `photos`, `shares`, `projects`, `project_changes` counts
   against your notes (or a pre-restore `pg_dump --schema-only` +
   `psql -c 'SELECT count(*) ...'` snapshot).
4. **The gallery is reachable**: open a share link in a browser; photos
   render (this also proves the data directory restore — renditions are
   served from disk, not the database).
5. **Sync still works**: a paired client's `GET /api/v1/projects/{id}/changes`
   pull returns the expected cursors and change records; a push of a
   no-op change is accepted idempotently.
6. **Version report**: `GET /api/v1/version` returns the expected
   `api_version`/`hub_version` (confirms you restored onto the intended
   Hub build).

If any step fails, treat the restore as failed: stop the Hub, re-check the
backup files (sizes, `pg_restore --list` output), and repeat. Do not let
clients sync against a partially restored Hub — their local state would
diverge from a corrupt baseline.
