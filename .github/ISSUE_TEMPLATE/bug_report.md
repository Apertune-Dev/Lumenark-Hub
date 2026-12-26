---
name: Bug report
about: Report incorrect behavior in the app, server, or documentation
title: "[Bug]: "
labels: ["bug", "needs-triage"]
assignees: ""
---

<!--
Lumenark Hub is currently in the planning stage: reports about documentation,
requirements, or specifications are just as welcome as app bugs.
-->

## Description

<!-- What happened? What did you expect to happen instead? -->

## Steps to reproduce

1. <!-- First step -->
2. <!-- Second step -->
3. <!-- ... -->

## Expected behavior

<!-- What should have happened? If this is a spec/docs issue, quote the requirement or scenario. -->

## Actual behavior

<!-- What actually happened? Include error messages if any. -->

## Environment

- **OS:** <!-- e.g. Fedora 45, Windows 11, macOS 15 -->
- **Hub version:** <!-- e.g. 0.1.0, or commit hash; or "docs only" -->
- **Install method:** <!-- e.g. podman container, bare metal, built from source -->
- **Browser:** <!-- for web gallery issues, e.g. Firefox 133, Chrome 131 -->

## Deployment details (if applicable)

- **PostgreSQL version:** <!-- e.g. 16.4 -->
- **Reverse proxy / TLS:** <!-- e.g. Caddy with automatic HTTPS, nginx -->

## Logs

<!-- Paste relevant log lines here. Remove any personal information (file
paths, names, tokens, keys). -->

```
<!-- paste logs here -->
```

## Data safety

<!-- If this bug could affect your original files, catalog, or sync state,
describe the risk. -->
- [ ] Original files were NOT modified
- [ ] Local catalog database was NOT corrupted
- [ ] No sync conflict was resolved without user confirmation
- [ ] This bug involves potential data loss or corruption
