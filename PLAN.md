# GameUP PLAN

Completed: P0.1 and T1–T24 (capabilities C1–C25; Linux packaging assets and
release-workflow integration with a passing dry run). Requirements and
acceptance criteria live in [`SPEC.md`](SPEC.md); status lives in
[`PROGRESS.md`](PROGRESS.md).

## Remaining tasks

- T25: Add the full developer/maintainer/agent documentation set (C26):
  architecture guide, development guide, release/packaging guide, end-user
  maintenance/troubleshooting guide, docs index, README/README.uk links, and
  updated `AGENTS.md`, keeping every command and path matching the repository.
- T26: Bump the crate version to `0.1.1` in `Cargo.toml`/`Cargo.lock`, run the
  full local gate (`cargo clippy --all-targets -- -D warnings`, `cargo test`,
  `code-review`), commit and push `master` and tag `v0.1.1`, then confirm the
  release workflow publishes all artifacts including `SHA256SUMS`, update
  `PROGRESS.md`, and commit the final status (no questions; autonomous).
