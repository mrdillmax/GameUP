# GameUP PLAN

Completed: P0.1 and T1–T26 (capabilities C1–C26), the Windows Inno Setup
installer release packaging slice, and refactor slices T27–T28. Requirements and acceptance criteria live in
[`SPEC.md`](SPEC.md); status lives in [`PROGRESS.md`](PROGRESS.md).

## Remaining tasks

- T29: Refactor the GUI (`src/gui/state.rs`, `src/gui/view.rs`, `src/gui/app.rs`)
  into focused submodules for screens/state transitions, dialogs/options,
  rendering pages/widgets, and eframe/worker glue while keeping the public API,
  `gameup-gui`, and `tests/gui_*.rs` behavior unchanged. Update
  `docs/architecture.md`.
- T30: Refactor the core sharing and selective-update pipeline
  (`src/share.rs` → `src/share/`, `src/updater.rs` → `src/updater/`) into
  focused submodules (share code/types, sender, receiver/metadata, planning;
  updater planning/writes/deletion/events) preserving public exports and tests.
  Update `docs/architecture.md`.
- T31: Refactor remaining large library modules (`src/reinstall.rs`,
  `src/history.rs`, `src/ziparch.rs`, `src/torrent.rs` and `src/lt.rs` where
  useful) into submodule directories, extract genuinely duplicated low-level
  helpers with identical semantics, and keep all behavior and tests unchanged.
  Update `docs/architecture.md`.
- T32: Sync documentation and agent instructions after the refactor
  (`docs/architecture.md`, `docs/development.md`, `AGENTS.md`, `CONTRIBUTING.md`,
  `PROGRESS.md`), ensure `tests/docs.rs` and `tests/packaging.rs` remain green,
  run the full local gate (`cargo test`,
  `cargo clippy --all-targets -- -D warnings`, release build, `code-review`),
  fix findings, commit and push, run a `workflow_dispatch` dry run, verify all
  artifacts and `SHA256SUMS`, and record the final status.
