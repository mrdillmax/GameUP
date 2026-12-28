# GameUP PLAN

Completed: P0.1 and T1–T26 (capabilities C1–C26), the Windows Inno Setup
installer release packaging slice, and refactor slices T27–T31. Requirements and acceptance criteria live in
[`SPEC.md`](SPEC.md); status lives in [`PROGRESS.md`](PROGRESS.md).

## Remaining tasks

- T32: Sync documentation and agent instructions after the refactor
  (`docs/architecture.md`, `docs/development.md`, `AGENTS.md`, `CONTRIBUTING.md`,
  `PROGRESS.md`), ensure `tests/docs.rs` and `tests/packaging.rs` remain green,
  run the full local gate (`cargo test`,
  `cargo clippy --all-targets -- -D warnings`, release build, `code-review`),
  fix findings, commit and push, run a `workflow_dispatch` dry run, verify all
  artifacts and `SHA256SUMS`, and record the final status.
