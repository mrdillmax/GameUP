# GameUP

Rust CLI that updates an installed game directory from an archive in a
BitTorrent swarm, downloading only the pieces that cover new or modified
files. ZIP archives are updated selectively; 7z/RAR archives (and
`--force-reinstall`) fall back to a clean full reinstall through 7-Zip.

## Architecture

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
  formats that cannot be selectively extracted.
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
- Atomic writes: stream-decompress to a sibling `.<name>.gameup.tmp`, verify
  size and CRC32, sync, then rename. On any failure remove the temp file and
  leave an existing local file untouched. Exit loudly on corrupt pieces or
  CRC32 mismatches.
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
- Integration tests use temp directories and a local loopback seeder; they
  require no external network. The 7z reinstall test skips green when `7z` is
  absent.
- Keep tests genuine: investigate failures rather than weakening or faking
  checks. Test ZIP parsing, diffing, pieces, and updater behavior without live
  peers.

## Language

Write code, comments, commits, plans, and docs in English. Reply to the user
in Ukrainian when the user writes Ukrainian.

## Rules

- Align before building: for non-trivial behavior or design changes,
  interview the user about the plan and design, wait for confirmation, and
  only then edit code.
- Work in vertical slices: make the relevant test go red first (`tdd`),
  implement the smallest change, then refactor. Prefer an existing helper, then
  the standard library, then new code. Leave unrelated dead code untouched.
- Before committing, run the tests and `code-review`; fix findings first.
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
- Editing this file or pointer docs: `writing-for-agents`.
- Coding discipline: `karpathy-guidelines`.
