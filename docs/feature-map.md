# Feature Map

What users do with Lumenark Hub, where they start, what they must see in the end, and the
requirements behind it. Derived from [`openspec/specs/`](../openspec/specs/) — it records no
status of its own; [roadmap.md](roadmap.md) is the only status source. After a change, try
the rows it touches against the running server, as a user would (AGENTS.md "Done means
proven"). A changed requirement name must be replaced here; `scripts/check_docs.py` names
the row.

## Set up and identify

| The user wants to | Starts at | Must see in the end | Requirements |
|---|---|---|---|
| Enroll the first owner | The enrollment flow of a Lumenark app against a fresh Hub | A recovery code shown once, and the owner key accepted on every request | `identity`: Owner Enrollment, API Key Generation, Request Authentication |
| Pair another application | A pairing code created in the owner's app | The new key listed under `GET /api/v1/keys`, and the code useless a second time | `identity`: Device Pairing, Pairing Code Security |
| Recover a lost owner key | The recovery flow with the recovery code | All old keys revoked, a new key and a new recovery code | `identity`: Owner Key Recovery, Recovery Code Rotation, Key Revocation |
| Install and operate the Hub | A container, package, or bare-metal install per [deployment.md](deployment.md) | `GET /api/v1/version` answers over HTTPS through the bundled TLS proxy (default stack), and remote plain-HTTP peers are refused | `platform`: Self-Hosted Deployment Modes, TLS for Remote Connections, Versioned API, Rust Backend, PostgreSQL Storage |
| Restore from a backup | The procedure in [backup-restore.md](backup-restore.md) | Galleries, shares, and projects as they were at the backup | `platform`: Backup and Restore Documentation |

## Share photos

| The user wants to | Starts at | Must see in the end | Requirements |
|---|---|---|---|
| Publish a gallery | The share dialog in Lumenark | A link that opens a browser gallery of web-sized images, without an account | `sharing`: Share Creation from the Lumenark UI, Unguessable Share Links; `web-gallery`: Gallery Views, Web-Sized Images Only, Share-Link Access Control |
| Choose what visitors may do | The tier and expiration when creating the share | Visitors can only do what the tier allows, and the link stops working at the expiration | `sharing`: Permission Tiers, Expiration Date; `web-gallery`: Server-Side Permission Enforcement |
| Change or revoke a share | Share management in Lumenark | The new tier or expiration at once, and a revoked link that no longer opens | `sharing`: Share Management, Live Share Content |
| Visit a shared gallery | The share link in a browser | Photos with renditions, and only the metadata the owner chose to show | `web-gallery`: Metadata Visibility, Accessibility, Rendition Cache Busting, One Rendition Format per Photo |
| Comment, rate, or tag as a guest | A photo page in the gallery | The contribution under my display name, which I can edit and delete again | `sharing`: Named Guest Contributions, Guest Contribution Lifecycle; `identity`: Guest Display Names |
| See guest feedback as the owner | The contribution counts and moderation list of a share | Every comment, rating, and color tag with its author, including hidden ones | `sharing`: Guest Feedback Reaches the Owner; `web-gallery`: Gallery Feedback Notifications |

## Collaborate and sync

| The user wants to | Starts at | Must see in the end | Requirements |
|---|---|---|---|
| Share a project with specific people | An invite code from the project owner | The invited person joins with their own identity and the granted role | `collaboration`: Project Sharing with Specific Users, Member Roles; `identity`: Project Invitation Join, Hub Owner Distinction |
| Edit a shared project offline | A Lumenark app without network | Local writes first, synced when the network allows, with no lost or duplicated changes | `sync`: Offline-First Local Writes, Change Records, Push and Pull with Sync Cursors, Baseline Sync, Idempotent Push; `collaboration`: Collaborator Editing |
| See another person's edits | The next pull, or the change hint on the event stream | Their changes in my app, attributed to them, in a deterministic order | `sync`: Server Change Notifications, Sync Records and Deterministic Ordering, Targeted Event Notifications; `collaboration`: Change Propagation, Attribution of Changes |
| Resolve a conflict | The conflict dialog in Lumenark | The server keeps my overwrite, or I stay out of sync, or I load the server version — my choice, per item or in bulk | `sync`: Conflict Detection, User-Confirmed Conflict Resolution, Resolutions Propagate, Resolution Audit |
| Ask a collaborator for a file | A file request in Lumenark | The file when a holder is online, and nothing deleted automatically anywhere | `collaboration`: On-Demand File Requests, Collaboration File Retention, Project File Deletion Setting; `sync`: Deletion File Propagation Stamps, Membership-Ended Answers |
| Remove a collaborator, or leave a project | The project members in Lumenark | Access ended at once for the whole user, and already-synced changes still attributed | `collaboration`: Collaborator Removal, Member Leaves Project, Project Deletion |
| Remove a photo from a shared project | The photo removal in Lumenark | The photo gone from every gallery and sync, with notices the clients act on | `collaboration`: Photo Deletion Notices |
| Push within the limits | A change push from a Lumenark app | Role-checked, size-limited, serialized pushes whose seq values never skip | `sync`: Role-Checked Pushes, Push Size Limit, Serialized Project Pushes; `collaboration`: Edit-Graph Version Compatibility, Web-Sized Renditions for Collaborators |

## Operate and stay safe

| The user wants to | Starts at | Must see in the end | Requirements |
|---|---|---|---|
| Watch what happened on the Hub | The owner audit view (`GET /api/v1/audit`) | The most recent audit entries, and non-owner keys refused | `platform`: Audit Log, Rate Limiting |
| Run without telemetry | A default install | Nothing sent to any other computer by default | `platform`: No Telemetry by Default |
| Install a release | The releases page or the container registry | A tag that matches the workspace version, with packages and the container image | `platform`: Automated Release Publishing, Apache-2.0 License |
