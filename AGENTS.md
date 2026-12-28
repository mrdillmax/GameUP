# GameUP

Rust tool that installs and updates a directory (games, applications, or any
archive content) from a local archive or a BitTorrent swarm, downloading only
the pieces that cover new or modified files. ZIP archives are updated
selectively; 7z/RAR archives (and `--force-reinstall`) fall back to a clean
full reinstall through 7-Zip.

## Project documentation map

- [`docs/README.md`](docs/README.md): index of all user, developer, maintainer,
  and agent guides. Start here when looking for documentation.
- [`docs/architecture.md`](docs/architecture.md): system overview, exhaustive
  `src/**/*.rs` module map, core data flows, invariants, persistence, and
  extension points.
- [`docs/development.md`](docs/development.md): build requirements, test
  layout, fixtures, debugging, platform notes, and conventions.
- [`docs/release.md`](docs/release.md): versioning, release workflow, local
  package builds, artifact verification, hotfix/rollback, and release docs sync.
- [`docs/maintenance.md`](docs/maintenance.md): end-user runtime dependencies,
  7-Zip, `doctor`/logs, stored settings/profiles/resume/history/work data,
  cleanup, and troubleshooting.
- [`docs/tui-checklist.md`](docs/tui-checklist.md) and
  [`docs/gui-checklist.md`](docs/gui-checklist.md): manual UI verification
  procedures; [`docs/zerotier-walkthrough.md`](docs/zerotier-walkthrough.md):
  two-machine VPN sharing walkthrough.
- [`README.md`](README.md) (English) and [`README.uk.md`](README.uk.md)
  (Ukrainian): end-user documentation; keep them in sync (equivalent
  documentation links) and free of developer/build setup.
- [`CONTRIBUTING.md`](CONTRIBUTING.md): contributor setup, build/run commands,
  local packaging, checks, and docs links.
- [`SPEC.md`](SPEC.md): current capabilities (C1–C27), limitations, policies,
  and change process. Read before planning or changing behavior; update when
  requirements change.
- [`PLAN.md`](PLAN.md): remaining tasks with scope and verification. Read
  before starting work.
- [`PROGRESS.md`](PROGRESS.md): current status snapshot and next tasks. Update
  after every completed slice.
- [`CODING_STANDARDS.md`](CODING_STANDARDS.md): code-review test/fixture
  standards.

## Architecture

All front-ends (TUI, GUI, CLI) call the library core directly; none spawns
another front-end or shells out to CLI commands. TUI is the primary interface,
then GUI, then plain CLI (target capabilities and interface priority are
tracked in [`SPEC.md`](SPEC.md)). Full module table and data flows live in
[`docs/architecture.md`](docs/architecture.md).

Core library modules (exported from [`src/lib.rs`](src/lib.rs)):

- [`src/ziparch/`](src/ziparch/mod.rs): ZIP/ZIP64 tail parser (Central Directory),
  byte-span mapping, lazy local headers, safe-path checks, streaming verified
  extraction (`store`, `deflate`, `zstd`).
- [`src/diff.rs`](src/diff.rs): local folder vs archive diff using uncompressed
  size and CRC32, auto-prefix detection, deletion/keep list, manifest entry
  construction.
- [`src/pieces.rs`](src/pieces.rs): pure byte-ranges-to-piece-indices mapping.
- [`src/torrent/`](src/torrent/mod.rs), [`src/lt/`](src/lt/mod.rs),
  [`native/lt_shim.cpp`](native/lt_shim.cpp), [`native/lt_shim.h`](native/lt_shim.h),
  [`build.rs`](build.rs): system `libtorrent-rasterbar` bindings (libtorrent
  2.0.5/2.0.10/2.1.x compatible), lazy `TorrentReader` (`Read + Seek`), SHA-256
  hashing, network limits, local seeder, torrent creation, resume integration.
- [`src/fingerprint.rs`](src/fingerprint.rs): SHA-256 normalization, file
  hashing, and expected-hash verification (C20).
- [`src/updater/`](src/updater/mod.rs): selective update pipeline, atomic file
  writes, orphan deletion, UI-agnostic progress events.
- [`src/reinstall/`](src/reinstall/mod.rs): archive format detection,
  staging-folder clean reinstall for 7z/RAR/forced reinstall, numbered
  multi-volume checks, external 7-Zip invocation (C2, C18).
- [`src/share/`](src/share/mod.rs): folder-to-torrent share build with
  exclusions, share-code encode/decode/fingerprint check, receiver
  piece-hash planning/selective apply with C4/C5 deletion, manifest, disk
  budget handling.
- [`src/verify.rs`](src/verify.rs): integrity verification and selective/
  fallback repair (C12).
- [`src/resume.rs`](src/resume.rs): opt-in interrupted-torrent resume state
  keyed by v1 info-hash (sibling state file plus partial archive directory).
- [`src/filter.rs`](src/filter.rs): opt-in include/exclude glob filters,
  validation, matching, plan description, and partial-install warning.
- [`src/history/`](src/history/mod.rs): opt-in rollback history snapshots
  (replaced/deleted files, manifest, or full previous target tree for
  reinstall), preview/cost reporting, atomic rollback with validation and
  permission preservation, and cleanup.
- [`src/disk.rs`](src/disk.rs): free/total space queries, net permanent change
  and temporary peak accounting, low-space budget checks (C5).
- [`src/manifest.rs`](src/manifest.rs): optional `.gameup-manifest` tracking
  for GameUP-installed files (C4).
- [`src/doctor.rs`](src/doctor.rs): environment diagnostics and opt-in logs
  (C19).
- [`src/profile.rs`](src/profile.rs): saved named target/source/options
  profiles (C15).
- [`src/settings.rs`](src/settings.rs), [`src/lifecycle.rs`](src/lifecycle.rs):
  persisted app/network settings, cache directory, temporary guards, deferred
  cleanup registry (C10, C14).
- [`src/format.rs`](src/format.rs): human-readable byte formatting.
- [`src/flow.rs`](src/flow.rs), [`src/progress.rs`](src/progress.rs),
  [`src/worker.rs`](src/worker.rs): shared front-end-agnostic plan/run/verify/
  share workers, progress state, and panic guard.
- [`src/picker.rs`](src/picker.rs): shared pure-Rust file/folder browser state,
  live filter, sorting, and navigation for the TUI and GUI (C22).
- [`src/fsutil.rs`](src/fsutil.rs): private shared filesystem helper for
  removing files, symlinks, or real directories with missing-path tolerance.

Front-ends and binaries:

- [`src/main.rs`](src/main.rs): thin `gameup` entry point delegating to `src/cli/`.
- [`src/cli/`](src/cli/mod.rs): `clap` CLI argument parsing, command handlers,
  output, and target/network helpers; bare `gameup` starts the TUI.
- [`src/tui/mod.rs`](src/tui/mod.rs), [`src/tui/app/`](src/tui/app/mod.rs),
  [`src/tui/model/`](src/tui/model/mod.rs),
  [`src/tui/view/`](src/tui/view/mod.rs), [`src/tui/theme.rs`](src/tui/theme.rs):
  `ratatui` + `crossterm` interactive terminal UI (primary interface, C6).
- [`src/bin/gameup-gui.rs`](src/bin/gameup-gui.rs), [`src/gui/mod.rs`](src/gui/mod.rs),
  [`src/gui/app/`](src/gui/app/mod.rs), [`src/gui/state/`](src/gui/state/mod.rs),
  [`src/gui/view/`](src/gui/view/mod.rs), [`src/gui/theme.rs`](src/gui/theme.rs):
  `egui`/`eframe` native desktop GUI (C7).

Submodule file map (every leaf also has a responsibility row in
[`docs/architecture.md`](docs/architecture.md)):

- `src/cli/`: `mod.rs`, `args.rs`, `common.rs`, `output.rs`, `target.rs`,
  `plan.rs`, `update.rs`, `verify.rs`, `torrent.rs`, `share.rs`, `cleanup.rs`,
  `history.rs`, `profile.rs`, `doctor.rs`.
- `src/tui/model/`: `mod.rs`, `flow.rs`, `forms.rs`, `input.rs`, `mouse.rs`,
  `options.rs`, `picker.rs`, `plan.rs`, `regions.rs`, `share.rs`, `verify.rs`.
- `src/tui/view/`: `mod.rs`, `common.rs`, `forms.rs`, `flow.rs`.
- `src/tui/app/`: `mod.rs`, `terminal.rs`, `workers.rs`.
- `src/gui/state/`: `mod.rs`, `flow.rs`, `plan.rs`, `setup.rs`, `share.rs`.
- `src/gui/view/`: `mod.rs`, `keys.rs`, `menu.rs`, `modals.rs`, `plan.rs`,
  `share.rs`, `widgets.rs`.
- `src/gui/app/`: `mod.rs`, `picker.rs`, `workers.rs`.
- `src/ziparch/`: `mod.rs`, `parser.rs`, `extract.rs`.
- `src/torrent/`: `mod.rs`, `fetcher.rs`, `reader.rs`, `seeder.rs`.
- `src/lt/`: `mod.rs`, `session.rs`, `tools.rs`.
- `src/updater/`: `mod.rs`, `plan.rs`, `update.rs`, `atomic.rs`, `auto.rs`.
- `src/share/`: `mod.rs`, `code.rs`, `sender.rs`, `metadata.rs`, `planning.rs`,
  `receiver.rs`.
- `src/reinstall/`: `mod.rs`, `format.rs`, `list.rs`, `plan.rs`, `apply.rs`.
- `src/history/`: `mod.rs`, `store.rs`, `capture.rs`, `cleanup.rs`,
  `rollback.rs`.

Supporting repository layout:

- [`packaging/linux/build-packages.sh`](packaging/linux/build-packages.sh):
  prebuilt-binary packager for tarballs, deb, rpm, and CLI/GUI AppImages;
  assets are `packaging/linux/gameup.desktop`, `gameup.svg`, `gameup.png`.
- [`packaging/rpm/gameup.spec.in`](packaging/rpm/gameup.spec.in) and
  [`packaging/arch/PKGBUILD.in`](packaging/arch/PKGBUILD.in): package templates.
- [`packaging/arch/build-in-container.sh`](packaging/arch/build-in-container.sh):
  Arch container build/makepkg/install/smoke-check script (root, x86_64).
- [`packaging/aur/gameup/PKGBUILD.in`](packaging/aur/gameup/PKGBUILD.in),
  [`packaging/aur/gameup-bin/PKGBUILD.in`](packaging/aur/gameup-bin/PKGBUILD.in),
  [`packaging/aur/prepare.sh`](packaging/aur/prepare.sh),
  [`packaging/aur/prepare-in-container.sh`](packaging/aur/prepare-in-container.sh),
  and [`packaging/aur/push.sh`](packaging/aur/push.sh): AUR source and prebuilt
  package templates, checksum/`.SRCINFO` preparation, and push helper; the
  `aur` release job publishes both packages on `v*` tags using the
  `AUR_SSH_PRIVATE_KEY` secret.
- [`packaging/windows/gameup.iss.in`](packaging/windows/gameup.iss.in) and
  [`packaging/windows/build-installer.sh`](packaging/windows/build-installer.sh):
  Inno Setup 6 installer template and builder for the Windows release `.exe`
  (per-user install, shortcuts, optional `PATH` entry, uninstaller).
- [`.github/workflows/release.yml`](.github/workflows/release.yml): prepare,
  Linux, Windows MSYS2 UCRT64, Arch container, and release/checksum/publish
  jobs; trigger on `v*` tags or manual `workflow_dispatch`.
- [`.githooks/pre-commit`](.githooks/pre-commit): pre-commit clippy + test gate.
- [`examples/inspect_zip.rs`](examples/inspect_zip.rs): ZIP inspection helper.
- `tests/`: integration and contract tests (`integration`, `network`,
  `filters`, `fingerprint`, `resume`, `history`, `profile`, `share`, `verify`,
  `tui_model`, `tui_view`, `tui_app`, `tui_pty`, `gui_state`, `gui_app`,
  `gui_view`, `packaging`, `docs`).
- `docs/`: guides, checklists, walkthrough, and screenshots.

## Invariants

- Selective update is ZIP-only: changed entries come from the Central
  Directory parsed from the archive tail; each changed entry's compressed span
  maps to torrent piece indices, and all other pieces stay unselected.
- Change detection requires downloading a file only when it is missing locally,
  its uncompressed size differs, or its CRC32 differs.
- Torrent pieces are fetched lazily by `TorrentReader` for bytes actually read.
  Keep piece selection inside `src/torrent/`; keep networking out of ZIP
  parsing, diffing, and extraction.
- Atomic writes (default mode): stream to a sibling `.<name>.gameup.tmp`
  (collision-safe fallback `.<name>.<pid>.<id>.gameup.tmp` when that name is
  taken), verify size and CRC32, sync, then rename. On any failure remove the
  temp file and leave an existing local file untouched. Exit loudly on corrupt
  pieces or CRC32 mismatches. Optional opt-in `--low-space` (with explicit
  `--confirm-low-space-risk`, C5) removes old files before writing/extracting
  and is explicitly non-atomic.
- Share receiver: validate the share code's info-hash and SHA-256 against
  fetched metadata before touching the target; download differing pieces into
  operation-private staging removed on drop; compare local pieces against the
  shared layout; write changed files via sibling temp+rename; apply the C4
  deletion policy from the torrent file list and reject symlinked/non-directory
  parents. Share-code sources reject include/exclude filters.
- 7z/RAR cannot be selectively extracted: use `src/reinstall/` (list/diff, extract
  to a sibling staging directory, swap into place only after success).
  `ziparch::reject_solid_archive` remains for callers that must reject them.
- Use `thiserror` in library modules and `anyhow` in the CLI binary.
- Reject archive entries whose paths escape the target root.
- Prebuilt releases target Linux x86_64 and Windows x86_64; the Arch package is
  built in an Arch container against Arch libraries. Linux packages share the
  Ubuntu 22.04 glibc baseline.

## Build, test, and package commands

Build requirements and platform setup live in [`CONTRIBUTING.md`](CONTRIBUTING.md)
and [`docs/development.md`](docs/development.md). `build.rs` honors `CXX`,
`AR`, `PKG_CONFIG`, `BOOST_ROOT`, and `MINGW_PREFIX`; runtime 7-Zip honors
`GAMEUP_7Z` or `--seven-zip`.

```sh
cargo build --locked
cargo run --bin gameup          # TUI (no arguments) or CLI subcommands
cargo run --bin gameup-gui      # desktop GUI
cargo build --release --locked --bins
cargo test
cargo clippy --all-targets -- -D warnings
cargo audit                     # cargo install --locked --version 0.23.0 cargo-audit
```

- Pre-commit gate: enable per clone with `git config core.hooksPath .githooks`;
  the hook runs `cargo clippy --all-targets -- -D warnings` and `cargo test`.
  Clippy is a hard gate: keep `--all-targets` warning-free.
- Integration tests use temp directories and a local loopback seeder; they
  require no external network. The 7z/RAR reinstall/verify tests skip green when
  `7z`/`rar` is absent (documented intentional skip). Keep tests genuine:
  investigate failures rather than weakening or faking checks; build fixtures
  with the `zip` crate when possible.
- `tests/packaging.rs` statically validates packaging assets, workflow jobs,
  pins, smoke checks, checksum patterns, and user/contributor packaging docs.
  `tests/docs.rs` validates Markdown link resolution, required guides, complete
  `src/**/*.rs` coverage in `docs/architecture.md`, EN/UK README link parity,
  and AGENTS/CONTRIBUTING references.
- Local Linux package build: see `CONTRIBUTING.md` and
  [`docs/release.md`](docs/release.md); `build-packages.sh --version VERSION
  --bin-dir target/release --out-dir dist --format ALL` (or
  `tar|deb|rpm|appimage`). Requires prebuilt binaries, packaging assets, and
  pinned `LINUXDEPLOY`/`APPIMAGETOOL` tools.
- Arch package: run `packaging/arch/build-in-container.sh --repo /src --out /out
  --version VERSION` as root in `archlinux:base-devel` with `/out` writable.
- Release workflow: dry run with `gh workflow run release.yml --ref master` or
  the Actions tab; publishing happens only on a pushed `v*` tag. Full
  versioning, job, artifact, verification, and hotfix/rollback procedures are in
  [`docs/release.md`](docs/release.md).

## Release and handoff procedure

1. Follow [`docs/release.md`](docs/release.md): bump `Cargo.toml` and
   `Cargo.lock` together, keep the tag `vX.Y.Z` equal to the crate version, and
   never move or reuse a published tag.
2. Run the full local gate (`cargo clippy --all-targets -- -D warnings`,
   `cargo test`, `cargo audit`, and `code-review`); fix findings before
   committing. Keep dependencies upgraded and GitHub Actions pinned to commit
   SHAs; the Dependency audit workflow runs `cargo audit` on pushes, pull
   requests, and weekly, and release workflow security controls are documented
   in [`docs/release.md`](docs/release.md).
3. Update [`PROGRESS.md`](PROGRESS.md) after every completed slice and
   [`PLAN.md`](PLAN.md) when tasks complete; commit code and docs together.
4. Release publishing is a separate, explicitly authorized step (for example
   T26 in `PLAN.md`). Dry runs build/smoke-check artifacts and upload checksums
   without publishing. Confirm all nine artifacts plus `SHA256SUMS`, and the
   `gameup` and `gameup-bin` AUR packages, after a tag release and record the
   result in `PROGRESS.md`.

## Documentation sync rules

- Update affected docs in the same change as code: flags/commands/paths in
  `README.md`, `README.uk.md`, `CONTRIBUTING.md`, and
  [`docs/maintenance.md`](docs/maintenance.md); module/flow/invariant changes in
  [`docs/architecture.md`](docs/architecture.md); build/test changes in
  [`docs/development.md`](docs/development.md); packaging/workflow/version
  changes in [`docs/release.md`](docs/release.md) and this file.
- Keep English `README.md` and Ukrainian `README.uk.md` in sync with equivalent
  documentation links and no build setup in end-user docs. All other code,
  comments, commits, plans, and docs are English.
- `docs/architecture.md` must literally list every `src/**/*.rs` file; add/remove
  entries when files change. Every relative Markdown link must resolve.
- Update `docs/README.md` when adding or moving guides, and ensure `AGENTS.md`
  and `CONTRIBUTING.md` reference maintained guides.
- Run `cargo test --test docs` and `cargo test --test packaging` after docs or
  packaging/workflow changes.

## Language

Write code, comments, commits, plans, and docs in English, except
`README.uk.md` which is Ukrainian. Reply to the user in Ukrainian when the user
writes Ukrainian.

## Rules and workflow

- Present a short plan before any work: state what you will do and why you
  chose that option, briefly and concisely.
- Align before building: for non-trivial behavior or design changes, interview
  the user one topic at a time about capabilities, limitations, and readiness
  criteria; explain options in plain language with pros, cons, and a
  recommendation; wait for confirmation and update `SPEC.md` / `PLAN.md` before
  editing implementation code.
- Tests first: make the relevant test go red (`tdd`), implement the smallest
  change, then refactor. Prefer an existing helper, then the standard library,
  then new code. Leave unrelated dead code untouched.
- When an end-to-end or pty test times out, reproduce the same sequence as a
  headless library-level test first: the pty layer adds terminal and render
  noise that masks core failures. Debug in a scratch test file under `tests/`
  (remove it before committing), then restore the end-to-end wrapper.
- Before committing, run the tests and `code-review`; fix findings first.
- Update `PROGRESS.md` after every completed slice and commit the code and docs.
- Never run `git push`, unless the user or the active `PLAN.md` task explicitly
  authorizes that release push. Never force-push or rewrite published tags.
- Match the existing code style and naming.
- Verify external facts (ZIP format details, libtorrent behavior, 7-Zip
  output) against sources you actually read: existing repo usage first, then
  `--help`, `man`, source, or official docs. Grep the old name when removing or
  renaming an option.
- Keep secrets, tokens, and personal share codes out of commits, logs, and
  published artifacts.

## Agent skills

- New behavior or bug fix: `tdd`.
- Unexplained failure: `diagnosing-bugs`.
- Pre-commit review: `code-review`.
- Writing or editing `AGENTS.md`, `SPEC.md`, `PLAN.md`, `PROGRESS.md`, or other
  agent-facing text: `writing-for-agents`.
- Coding discipline: `karpathy-guidelines`.
