# GameUP PLAN

Completed: P0.1 and T1–T20 (capabilities C1–C22). Requirements and acceptance
criteria live in [`SPEC.md`](SPEC.md); status lives in [`PROGRESS.md`](PROGRESS.md).

Remaining tasks follow the repo's test-first rule: write the failing test or
check that matches the acceptance criterion, implement the smallest change,
refactor, run all tests, update `PROGRESS.md`, and commit. Verification listed
per task is in addition to `cargo test` and pre-commit code review.

## Remaining tasks

### T21 — Prebuilt Linux and Windows releases (C23)

- Dependencies: none; release build already works on Linux.
- Scope:
  - Add a GitHub Actions workflow triggered on tags `v*` (and a manual
    `workflow_dispatch` for dry runs) building Linux x86_64 on `ubuntu-latest`
    and Windows x86_64 on `windows-latest` through MSYS2/MinGW with
    `g++`, `pkg-config`, `libtorrent-rasterbar`, and Boost.
  - Build both binaries (`gameup` and `gameup-gui`) per platform and publish
    `.tar.gz` (Linux) and `.zip` (Windows) plus a SHA-256 checksum file to the
    GitHub Release for the tag.
  - Adapt `build.rs` and `native/` for Windows toolchains: compiler/archiver
    selection, C++ runtime linking (`-lstdc++` vs Windows equivalent), and
    Boost/libtorrent discovery without Linux-only paths.
  - Add workflow smoke verification that both binaries exist and respond to
    `--help`/`--version` where the runner can execute them.
- Verification: workflow run produces downloadable Linux and Windows archives
  containing both binaries and checksums; both platform builds succeed from a
  clean checkout in CI; existing `cargo test` and clippy stay green on Linux.

### T22 — End-user README rewrite in English and Ukrainian (C24)

- Dependencies: none required; link to T21 release artifacts when available.
- Scope:
  - Rewrite `README.md` (English) and add `README.uk.md` (Ukrainian) at the
    repository root with equivalent, end-user-focused content and language
    switcher links.
  - Cover what GameUP does, key features, download/install from GitHub Releases,
    and quick-start flows for the TUI and GUI (not developer setup).
  - Create/add a hero/banner image and real UI screenshots of TUI and GUI
    flows, stored under `docs/images/` (or equivalent assets folder), and embed
    them in both READMEs.
  - Move developer/build requirements into a short `CONTRIBUTING.md` (or
    `docs/development.md`) linked from the READMEs; keep `AGENTS.md` for agent
    workflow rules.
  - Use the `stop-slop` and `technical-documentation` skills.
- Verification: both language versions are complete and equivalent; every
  command, flag, and claim matches current behavior; images load; quick-start
  steps work against the current build/release artifacts; README contains no
  developer build wall; links checked.

## Independence summary

- T21 and T22 are independent and can run in parallel.
