# GameUP PLAN

Completed: P0.1 and T1–T22 (capabilities C1–C24). Requirements and acceptance
criteria live in [`SPEC.md`](SPEC.md); status lives in [`PROGRESS.md`](PROGRESS.md).

## Remaining tasks

- T23: Add Linux packaging assets and reusable packaging scripts for release
  artifacts: desktop entry, `gameup` icon, portable `.tar.gz`/`.tar.xz`, `.deb`,
  `.rpm`, Arch `.pkg.tar.zst` (built in an Arch Linux environment), and CLI/GUI
  AppImages (C25). Add tests that validate the assets, metadata, and workflow
  contract.
- T24: Integrate the Linux packaging builds into `.github/workflows/release.yml`
  with smoke checks for each format, include all artifacts in `SHA256SUMS`, and
  prove the workflow with a `workflow_dispatch` dry run. Update
  `SPEC.md`/`PROGRESS.md` and the English/Ukrainian READMEs plus `CONTRIBUTING.md`
  for the new downloads (C25).
- T25: Add the full developer/maintainer/agent documentation set (C26):
  architecture guide, development guide, release/packaging guide, end-user
  maintenance/troubleshooting guide, docs index, README/README.uk links, and
  updated `AGENTS.md`, keeping every command and path matching the repository.
- T26: Bump the crate version to `0.1.1` in `Cargo.toml`/`Cargo.lock`, run the
  full local gate (`cargo clippy --all-targets -- -D warnings`, `cargo test`,
  `code-review`), commit and push `master` and tag `v0.1.1`, then confirm the
  release workflow publishes all artifacts including `SHA256SUMS`, update
  `PROGRESS.md`, and commit the final status (no questions; autonomous).
