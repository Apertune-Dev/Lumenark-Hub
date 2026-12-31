## What changed

<!-- Summary of the change. -->

## Why

<!-- Link the issue, OpenSpec change, or spec requirement this addresses.
Implementation changes require an approved spec or active OpenSpec change. -->

## Proof

<!-- What shows that it works: tests that fail without the change, and what you
tried against the running server (which requests or gallery pages, on which
system). See "Done means proven" in [AGENTS.md](../AGENTS.md#done-means-proven)
and the rows of [docs/feature-map.md](../docs/feature-map.md) the change touches. -->

## Not tried

<!-- Systems, deployment modes, and steps that nobody tried, or "Nothing". -->

## Review

<!-- Which steps of "Done means proven" were left out, and why. Who looked at
it without having written it, what they found, and which checks the
corrections became. -->

## Verification

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace --all-targets` passes
- [ ] `python3 scripts/check_docs.py` passes
- [ ] `python3 -m unittest discover -s scripts -p 'test_*.py'` passes
- [ ] Hand testing performed (describe in Proof above)

## Dependencies and notices

- [ ] No new dependencies or bundled assets, OR `docs/dependencies.md` and the
      generated `NOTICE` are updated per [docs/licensing.md](../docs/licensing.md)

## Screenshots

<!-- For user-interface changes (gallery pages). -->
