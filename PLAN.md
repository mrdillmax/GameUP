# GameUP PLAN

Completed: P0.1 and T1–T25 (capabilities C1–C26; Linux packaging assets,
release-workflow integration with a passing dry run, and the full developer/
maintainer/agent documentation set with static docs contract tests).
Requirements and acceptance criteria live in [`SPEC.md`](SPEC.md); status lives
in [`PROGRESS.md`](PROGRESS.md).

## In progress

- T26: Bump the crate version to `0.1.1` in `Cargo.toml`/`Cargo.lock`, run the
  full local gate (`cargo clippy --all-targets -- -D warnings`, `cargo test`,
  `code-review`), commit and push `master` and tag `v0.1.1`, then confirm the
  release workflow publishes all artifacts including `SHA256SUMS`, update
  `PROGRESS.md`, and commit the final status (no questions; autonomous).

## Remaining tasks

- None.
