# GameUP PLAN

Completed: P0.1 and T1–T21 (capabilities C1–C23). Requirements and acceptance
criteria live in [`SPEC.md`](SPEC.md); status lives in [`PROGRESS.md`](PROGRESS.md).

Remaining tasks follow the repo's test-first rule: write the failing test or
check that matches the acceptance criterion, implement the smallest change,
refactor, run all tests, update `PROGRESS.md`, and commit. Verification listed
per task is in addition to `cargo test` and pre-commit code review.

## Remaining tasks

### T22 — End-user README rewrite in English and Ukrainian (C24)

- Dependencies: none required; link to release artifacts from the release
  workflow when available.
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

- T22 is the only remaining task; it can be done independently of future work.
