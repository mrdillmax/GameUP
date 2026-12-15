# GameUP PLAN

Status: Draft — task ordering and dependencies; see [`PROGRESS.md`](PROGRESS.md)
for live status and [`SPEC.md`](SPEC.md) for acceptance criteria.

Each task follows the repo's test-first rule: write the failing test that
matches its acceptance criterion, implement the smallest change, refactor, run
all tests, update `PROGRESS.md`, and commit. Verification listed per task is in
addition to `cargo test` and pre-commit code review.

## P0 — Requirements clarification (current gate)

- **P0.1** Resolve open decisions in `SPEC.md` with the user one topic at a time
  (disk accounting, P2P transport, TUI/GUI approach, `PEC.md` naming;
  deletion policy resolved 2026-12-15).
  - Dependencies: none.
  - Verification: every Open decision in `SPEC.md` has an agreed answer and
    acceptance criteria are unambiguous.

Implementation code does not start until P0.1 is complete for the relevant
task.

## Tasks

### T1 — Accurate disk-space accounting (C5)

- Dependencies: P0.1 (disk accounting decision).
- Scope: compute net permanent change and separate temporary peak; surface both
  in plan events and CLI/TUI/GUI models; fail/warn before destructive work when
  space is insufficient.
- Verification: unit tests over synthetic size tables for replacement with
  small net delta and large temp peak; CLI test/assertion that replacing a large
  file reports the small net difference; low-space failure test.

### T2 — Deletion warning/list, keep-selection, and optional manifest (C4)

- Dependencies: P0.1 (deletion tracking decision — resolved).
- Scope: by default list every local file absent from the new archive, emit a
  pre-deletion warning with that exact list, delete all after confirmation, and
  let the user choose which listed files to keep across local, torrent,
  reinstall, CLI/TUI/GUI paths; preserve kept files across the reinstall staging
  swap; add optional manifest mode (opt-in) that records GameUP-installed files.
- Verification: tests for warning/list contents, default deletion after
  confirmation, kept-file retention in update and reinstall, non-interactive
  explicit-confirmation guard, optional manifest recording/updating without
  changing defaults, and path-traversal protection.

### T3 — General non-game content support and tests (C9)

- Dependencies: P0.1 (confirm no extra constraints).
- Scope: verify and document arbitrary application/archive layouts; remove any
  game-only assumptions from CLI text.
- Verification: integration test installing and updating a non-game archive
  layout; README/help wording check.
- Independent of: T1, T2, T4, T5, T6, T7.

### T4 — Core option and event surface for UIs

- Dependencies: T1, T2 (options/events must expose disk accounting and deletion
  controls before UIs bind to them).
- Scope: stable UI-agnostic plan/progress/result events for plan/update/install,
  disk net/temp figures, keep-removed toggle, torrent/share status.
- Verification: unit tests compile and assert event payloads for each operation;
  no terminal/network code inside core modules.

### T5 — TUI (C6)

- Dependencies: T4.
- Scope: interactive terminal flow for plan/update/install, local and torrent
  sources, disk display, deletion toggles, progress, confirmation, result;
  keybinding help.
- Verification: headless state-transition tests (no real terminal); documented
  manual checklist against local archive and loopback torrent.
- Independent of: T6, T7.

### T6 — P2P update sharing between people (C8)

- Dependencies: P0.1 (transport/UX decision); core torrent work already exists.
- Scope: sender share command/mode that creates and seeds a share and exposes a
  simple address/link/token; receiver flow accepting that share; explicit peer
  support for VPN/ZeroTier networks; selective download preserved for ZIP.
- Verification: automated loopback/two-process test (share -> connect -> plan ->
  selective update -> teardown); documented two-machine ZeroTier walkthrough.
- Independent of: T1, T2, T4 (if not exposed in UI yet), T5, T7. UI exposure of
  sharing can be added after T4/T5/T7 without blocking core sharing.

### T7 — GUI (C7)

- Dependencies: T4.
- Scope: desktop GUI covering all plan/update/install, source selection, disk
  display, deletion controls, progress, result flows.
- Verification: automated model/state tests; Linux build; documented manual
  checklist against local archive and torrent.
- Independent of: T5, T6.

### T8 — Release hardening and docs

- Dependencies: T1, T2, T3, T4, T5, T6, T7 (or explicitly deferred items
  recorded in SPEC/PROGRESS).
- Scope: end-to-end checks on real archive/game data, update README/AGENTS/
  SPEC/PLAN/PROGRESS, release build, final code review.
- Verification: full test suite green; documented real-data plan/update result;
  release binary builds; git history clean; no push.

## Independence summary

- After P0.1, T1, T2, T3, and T6 can proceed in parallel without waiting on each
  other.
- After T4, T5 and T7 are independent of each other and of T6.
- T3 is independent of every other implementation task.
- T8 waits on all non-deferred tasks.
