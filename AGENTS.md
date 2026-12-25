# GameUP

Rust tool that installs and updates a directory (games, applications, or any
archive content) from a local archive or a BitTorrent swarm, downloading only
the pieces that cover new or modified files. ZIP archives are updated
selectively; 7z/RAR archives (and `--force-reinstall`) fall back to a clean
full reinstall through 7-Zip.

## Project docs

- [`SPEC.md`](SPEC.md): target capabilities, limitations, and completion
  criteria. Read before planning or changing behavior; update when requirements
  change.
- [`PLAN.md`](PLAN.md): ordered task list, dependencies, independent tasks, and
  per-task verification. Read before starting work.
- [`PROGRESS.md`](PROGRESS.md): what is done, current task, and next steps.
  Update after every completed slice.

## Architecture

All front-ends (TUI, GUI, CLI) call the library core directly; none spawns
another front-end or shells out to CLI commands. TUI is the primary interface,
then GUI, then plain CLI (target capabilities and interface priority are
tracked in [`SPEC.md`](SPEC.md)).

Current baseline CLI architecture:

- [`src/ziparch.rs`](src/ziparch.rs): ZIP tail parser (Central Directory and
  ZIP64), byte-span mapping, and streaming verified extraction (`store`,
  `deflate`, `zstd`).
- [`src/diff.rs`](src/diff.rs): local folder vs archive diff using uncompressed
  size and CRC32, plus the optional orphan delete list.
- [`src/pieces.rs`](src/pieces.rs): pure byte-ranges-to-piece-indices mapping.
- [`src/torrent.rs`](src/torrent.rs), [`src/lt.rs`](src/lt.rs),
  [`native/lt_shim.cpp`](native/lt_shim.cpp): system `libtorrent-rasterbar`
  bindings, lazy `TorrentReader` (`Read + Seek`), and local seeder.
- [`src/updater.rs`](src/updater.rs): selective update pipeline, atomic file
  writes, and UI-agnostic progress events.
- [`src/reinstall.rs`](src/reinstall.rs): staging-folder clean reinstall for
  formats that cannot be selectively extracted, including multi-volume archives
  (missing-volume validation and clear errors).
- [`src/share.rs`](src/share.rs): folder-to-torrent share build with
  exclusions, share-code encode/decode/fingerprint check, and receiver
  piece-hash planning/selective apply with C4/C5(deletion, manifest, disk
  budget) handling.
- [`src/resume.rs`](src/resume.rs): opt-in interrupted-torrent resume state
  keyed by v1 info-hash (sibling state file plus partial archive directory).
- [`src/filter.rs`](src/filter.rs): opt-in include/exclude glob filters,
  validation, matching, plan description, and partial-install warning.
- [`src/history.rs`](src/history.rs): opt-in rollback history snapshots
  (replaced/deleted files, manifest, or full previous target tree for
  reinstall), preview/cost reporting, atomic rollback with validation and
  permission preservation, and cleanup.
- [`src/doctor.rs`](src/doctor.rs): environment diagnostics (`doctor` checks
  7z/RAR support, permissions, free space, network port, archive readability)
  and the opt-in plain-text operation log (`--log FILE`).
- [`src/main.rs`](src/main.rs): `clap` CLI and output formatting.

## Invariants

- Selective update is ZIP-only: changed entries come from the Central
  Directory parsed from the archive tail; each changed entry's compressed span
  maps to torrent piece indices, and all other pieces stay unselected.
- Change detection requires downloading a file only when it is missing locally,
  its uncompressed size differs, or its CRC32 differs.
- Torrent pieces are fetched lazily by `TorrentReader` for bytes actually read.
  Keep piece selection inside `src/torrent.rs`; keep networking out of ZIP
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
  parents.
- 7z/RAR cannot be selectively extracted: use `reinstall.rs` (list/diff, extract
  to a sibling staging directory, swap into place only after success).
  `ziparch::reject_solid_archive` remains for callers that must reject them.
- Use `thiserror` in library modules and `anyhow` in the CLI binary.
- Reject archive entries whose paths escape the game root.

## Build and tests

Build needs `g++` (C++17), `pkg-config` with `libtorrent-rasterbar`, Boost
headers (`BOOST_ROOT`, system, or `~/.local`), and optionally `7z`
(`GAMEUP_7Z` overrides the executable path).

- Run `cargo test` for unit and integration tests.
- Pre-commit gate: enable per clone with `git config core.hooksPath
  .githooks`; the hook runs `cargo clippy --all-targets -- -D warnings`
  and `cargo test`. Clippy is a hard gate: keep `--all-targets` warning-free.
- Integration tests use temp directories and a local loopback seeder; they
  require no external network. Tests that exercise or depend on the system
  `7z`/`rar` tools skip green when the tool is absent (documented intentional
  skips).
- Keep tests genuine: investigate failures rather than weakening or faking
  checks. Test ZIP parsing, diffing, pieces, and updater behavior without live
  peers.

## Language

Write code, comments, commits, plans, and docs in English. Reply to the user
in Ukrainian when the user writes Ukrainian.

## Rules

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
  noise that masks core failures. Debug in a scratch test file under
  `tests/` (remove it before committing), then restore the end-to-end wrapper.
- Before committing, run the tests and `code-review`; fix findings first.
- Update `PROGRESS.md` after every completed slice and commit the code and docs.
- Never run `git push`.
- Match the existing code style and naming.
- Verify external facts (ZIP format details, libtorrent behavior, 7-Zip
  output) against sources you actually read: existing repo usage first, then
  `--help`, `man`, source, or official docs. Grep the old name when removing or
  renaming an option.

## Agent skills

- New behavior or bug fix: `tdd`.
- Unexplained failure: `diagnosing-bugs`.
- Pre-commit review: `code-review`.
- Writing or editing `AGENTS.md`, `SPEC.md`, `PLAN.md`, `PROGRESS.md`, or other
  agent-facing text: `writing-for-agents`.
- Coding discipline: `karpathy-guidelines`.
