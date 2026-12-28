# GameUP PLAN

Status: Complete — P0.1 and T1–T20 are complete. Acceptance criteria live in
[`SPEC.md`](SPEC.md) and final status in [`PROGRESS.md`](PROGRESS.md).

Each task follows the repo's test-first rule: write the failing test that
matches its acceptance criterion, implement the smallest change, refactor, run
all tests, update `PROGRESS.md`, and commit. Verification listed per task is in
addition to `cargo test` and pre-commit code review.

## P0 — Requirements clarification (current gate)

- **P0.1 (complete)** Requirements clarification finished: `PEC.md` confirmed as
  `SPEC.md`; all decisions in `SPEC.md` are resolved.
  - Dependencies: none.
  - Verification: every decision in `SPEC.md` has an agreed answer and
    acceptance criteria are unambiguous.

Implementation proceeds task by task in dependency order; tests come first.

## Tasks

### T1 — Disk-space accounting and low-space mode (C5) ✅

- Dependencies: P0.1 disk decision (resolved).
- Scope: default atomic mode reports net permanent change and temporary peak,
  blocks before destructive work below peak; optional economical mode requires
  explicit risk warning and replaces old files before writing new ones.
- Verification: unit tests with synthetic size tables for net delta and peak;
  output on a replacement update shows small net change; default low-space block
  test; low-space mode risk-confirmation and non-atomic path test.

### T2 — Deletion warning/list, keep-selection, optional manifest (C4) ✅

- Dependencies: P0.1 deletion decision (resolved).
- Scope: by default list local files absent from the new archive, emit a
  pre-deletion warning with exact list, delete all after confirmation, and let
  the user choose which listed files to keep across local/torrent/reinstall and
  all UIs; preserve kept files across reinstall staging swap; add optional
  opt-in manifest mode.
- Verification: tests for warning/list contents, default deletion after
  confirmation, kept-file retention in update and reinstall, explicit
  non-interactive confirmation guard, optional manifest recording/updating
  without changing defaults, path-traversal protection.

### T3 — General non-game content and auto-prefix (C9, C11) ✅

- Dependencies: P0.1 confirmation of general support (resolved); no dependency
  on T1/T2/T4/T5/T6/T7.
- Scope: verify/document arbitrary application/archive layouts; remove game-only
  assumptions; detect single-root archive prefix automatically and show it,
  preserving explicit override and multi-root fallback.
- Verification: integration test installing/updating non-game archive layout;
  tests for auto-prefix single-root, multi-root fallback, explicit override and
  plan display.
- Independent of: every other implementation task.

### T4 — Core UI surface, lightweight lifecycle, and settings (C10, C6/C7 foundation) ✅

- Dependencies: T1, T2 (disk/deletion options/events must exist first).
- Scope: stable UI-agnostic plan/progress/result events for plan/update/install;
  lightweight default cleanup of temp/work data; optional completion prompt to
  clean caches now or defer and clean later; settings storage; front-ends call
  library directly with no CLI subprocess.
- Verification: unit tests assert event payloads; cleanup tests prove default
  removes work/temp and deferred cleanup removes only declared items later;
  settings round-trip; architecture check no UI shelling to CLI.

### T5 — TUI, primary interface (C6) ✅

- Dependencies: T4.
- Scope: `ratatui` + `crossterm` interactive terminal flow for plan/update/
  install, local and torrent sources, disk net/peak and low-space mode
  warning, deletion warning/list with keep selection, cleanup prompt, progress,
  confirmation, result, keybinding help; keyboard-primary input plus mouse
  control (clicks, checkboxes, list navigation, scrolling) with keyboard
  equivalents for every mouse action. The verify flow surfaces after the T8
  core lands (C6 does not require verify in the TUI).
- Verification: headless state/event-transition tests (no real terminal) for
  both keyboard and mouse mappings; documented manual checklist against local
  archive and loopback torrent.
- Independent of: T6, T7, and optional core features that can be surfaced later.

### T6 — GUI (C7) ✅

- Dependencies: T4.
- Scope: `egui`/`eframe` native desktop GUI (no webview/Node) covering the
  same flows as T5 except the in-app help screen, including disk impact,
  deletion controls, low-space mode risk confirmation, cleanup prompt,
  progress, result; mouse and keyboard input. Separate `gameup-gui` binary;
  one window with page-style screens and egui modal confirmation dialogs;
  GUI-owned egui state layer reusing the core commands/workers (not the TUI
  model).
- Slices:
  1. Scaffolding: `gameup-gui` binary, egui/eframe dependency, window with
     main-menu navigation, headless state-layer tests, and worker plumbing:
     the shared panic-guard (`src/worker.rs`, used by both front-ends) plus
     a generic worker spawn; the concrete plan/run workers and the progress
     channel land with the flows in slices 2–3.
  2. Source/target/prefix forms, options (force reinstall, manifest, orphan
     deletion, low-space risk, DHT/LSD/peers), plan review with deletion
     keep-selection and disk impact; install-replace confirmation modal and
     minimal working/error pages for the async plan worker.
  3. Execution: full working/progress screen, confirmation modals (low-space,
     deletion, cleanup), result, completion prompt, cleanup, error screens.
  4. Polish/docs: keyboard and mouse reachability of every flow,
     `docs/gui-checklist.md`, manual verification against a local archive
     and a loopback torrent.
- Verification: automated headless state tests (no display); Linux build;
  documented manual checklist against local archive and torrent.
- Independent of: T5, T7.

### T7 — P2P update sharing between people (C8) ✅

- Dependencies: P0.1 P2P transport and folder-sharing mode decisions (resolved);
  core torrent support already exists.
- Scope: share archives and folders directly as multi-file torrents with a
  file/folder exclusion tree (all selected by default; excluded entries omitted
  from the torrent), simple share code (name, magnet/info-hash, sender IP:port,
  SHA-256), direct ZeroTier/LAN peer support, optional DHT/tracker toggle;
  receiver gets metadata, computes local piece hashes over the same file order
  and piece layout, downloads only differing pieces, writes only changed files
  atomically; deletion warning/keep flow uses the torrent file list; no
  temporary snapshot/delta archive copies.
- Slices:
  1. Share primitives: folder walk with exclusions into one multi-file torrent
     (native shim), info-hash and info-dictionary SHA-256, share-code
     encode/decode/validation, metadata fetch over magnet with fingerprint
     check; loopback test where a seeded folder share is reached from its share
     code.
  2. Receiver folder flow: expected layout, local piece hashing against target
     files, selective piece download into staging, atomic per-file writes,
     C4 deletion list from the torrent file list; loopback plan+update test
     including excluded entries and kept files.
  3. Surfaces: CLI `share` and share-code source; TUI share screen/status and
     receiver source mode; GUI share page and receiver source mode; copyable
     share code and fingerprint display.
  4. Docs: ZeroTier two-machine walkthrough, manual checklists, README.
- Verification: automated loopback/two-process test (share -> connect ->
  metadata -> local piece-hash comparison -> selective transfer -> teardown)
  for archive and folder sources, including excluded files/folders never
  shared and only differing pieces downloaded; documented two-machine ZeroTier
  walkthrough.
- Independent of: T1, T2, T4, T5, T6 for core sharing; exposing share status in
  TUI/GUI comes after their foundations.

### T8 — Integrity verification and repair (`verify`) (C12) ✅

- Dependencies: core diff/torrent already exists; no dependency on T4/T5/T6/T7.
- Scope: check installed target, report missing/size/CRC mismatches, repair only
  affected files through selective/fallback pipeline; expose the flow in the
  TUI/GUI after the core lands (T5/T6 defer it to this task).
- Verification: corrupt/delete/alter fixtures detected exactly and repaired only
  for affected files; clean report afterwards.
- Independent of: T1 (except disk checks can integrate later), T2, T4, T5, T6,
  T7, T9–T16.

### T9 — Resume interrupted updates (C13) ✅

- Dependencies: core torrent support; no dependency on T4/T5/T6/T7.
- Scope: persist torrent resume state/pieces on interruption; continue next run;
  remove artifacts on default successful completion/discard.
- Verification: interrupt partial piece download, resume and finish with valid
  CRC; cleanup/discard removes resume artifacts.
- Independent of: T1, T2, T3, T4, T5, T6, T7, T8, T10–T16.

### T10 — Transfer limits and network settings (C14) ✅

- Dependencies: core shim/session settings; no dependency on T4/T5/T6/T7.
- Scope: download/upload limits, connection limits, listen port in config and
  exposed by front-ends after T4; pass to libtorrent shim.
- Verification: settings reach shim, config round-trip, throttled loopback test.
- Independent of: T1, T2, T3, T5, T6, T7, T8, T9, T11–T16 except UI exposure
  after T4.

### T11 — Profiles/library (C15) ✅

- Dependencies: T4 (settings/event surface) for UI integration; persistence
  core can start after P0.1.
- Scope: save named target dirs, sources, prefix, options; list/select entries;
  launch plan/update/verify from front-ends.
- Verification: persistence round-trip all fields; invalid paths reported safely;
  TUI/GUI select profile and reach update flow.
- Independent of: T5, T6, T7, T8, T9, T10, T12–T16 apart from T4.

### T12 — Optional rollback history (C16) ✅

- Dependencies: T2 (manifest/ownership), T4 (settings/cleanup lifecycle).
- Scope: opt-in only, off by default; keep previous replaced files/state; restore
  previous version; show disk usage; cleanup removes history.
- Verification: disabled mode creates no history; enabled rollback restores
  previous files after bad update; disk usage reported; cleanup deletes data.
- Independent of: T5, T6, T7, T8, T9, T10, T11, T13–T16.

### T13 — Optional include/exclude filters (C17) ✅

- Dependencies: T2 (deletion/filter semantics interaction).
- Scope: opt-in only, off by default; glob include/exclude patterns; warn partial
  installs may break program; show effective filter in plan; safe deletion.
- Verification: included/excluded entries applied/skipped; deletion respects
  filtered expected files safely; warning shown; default unchanged.
- Independent of: T4, T5, T6, T7, T8, T9, T10, T11, T12, T14–T16.

### T14 — Multi-volume archives (C18) ✅

- Dependencies: existing ZIP/7z/RAR reinstall paths; independent of other
  new tasks.
- Scope: list/extract split archives (`.7z.001`, split ZIP, multi-part RAR)
  through reinstall path; clear missing-volume errors.
- Verification: integration fixture for a real numbered 7z volume set lists and
  reinstalls; unit tests cover numbered-volume gaps and split ZIP rejection.
  Missing-volume errors are explicit.
- Independent of: T1–T13, T15, T16.

### T15 — Diagnostics and logs (`doctor`) (C19) ✅

- Dependencies: P0.1; independent of other new tasks.
- Scope: environment checks (7z/rar, permissions, free space, network/port,
  archive readability); opt-in readable log; default creates no large logs.
- Verification: pass/fail per check with actionable messages; log contains
  operation phases without secrets; default no large log.
- Independent of: T1–T14, T16.

### T16 — SHA-256 fingerprint and signature verification (C20) ✅

- Dependencies: core archive/torrent metadata; share code integration with T7
  only for embedding/checking fingerprint.
- Scope: display SHA-256 fingerprints for archives/shares; verify expected
  hashes/signatures before extraction/sharing; fail loudly on mismatch.
- Verification: matching hash succeeds; wrong hash fails before target changes;
  share code carries/checks fingerprint; UI displays fingerprint.
- Independent of: T1–T6, T8–T15; embedding in share code waits for T7.

### T17 — Release hardening and docs ✅

- Dependencies: all non-deferred tasks above.
- Scope: end-to-end checks on real archive/target data, update README/AGENTS/
  SPEC/PLAN/PROGRESS, release build, final code review.
- Verification: full test suite green; documented real-data result; release
  binary builds; git history clean; no push.

### T18 — Balanced TUI and GUI visual design (C21) ✅

- Dependencies: T5, T6.
- Scope: refine the graphite + warm-amber (`#E0A458`) theme and layout balance:
  TUI centered/framed OpenCode-inspired composition with comfortable spacing
  (preserving existing hit regions and mouse controls); GUI larger type scale,
  balanced shell proportions, and crisp action cards/buttons.
- Verification: `tui_view`, `gui_view`, `tui_model`, `gui_state`, `gui_app`
  green; `cargo clippy --all-targets -- -D warnings` clean.

### T19 — Built-in interactive file and folder picker (C22) ✅

- Dependencies: T18.
- Scope: shared pure-Rust `src/picker.rs` (`fzf`/`ncdu`-style live substring
  filter, directories-first sorting with file sizes, parent navigation, and
  archive/torrent/folder modes). Directory sizes are not recursively calculated.
  Integrate `Browse` overlay/modal into TUI (`Source`, `Target`,
  `Share folder`) and GUI (`Setup`, `Share folder`) with keyboard + mouse.
- Verification: unit tests for `picker.rs` (filtering, sorting, navigation,
  numbered-volume and mode matching); headless TUI and GUI integration tests
  cover opening, filtering, selecting, and cancelling.

### T20 — P1 verification and docs sync ✅

- Dependencies: T18, T19.
- Scope: run the full suite and clippy, update `PROGRESS.md`, `SPEC.md`, and
  `PLAN.md` statuses, and sync the TUI/GUI picker checklists.
- Verification: full `cargo test` passes and
  `cargo clippy --all-targets -- -D warnings` is warning-free.

## Independence summary

- After P0.1, T1, T2, T3, T7, T8, T9, T10, T14, T15, and T16 can proceed in
  parallel; T3, T14, and T15 have no dependencies on other implementation tasks.
- After T4, T5 and T6 are independent of each other and of T7; optional features
  T11–T13 gain UI exposure after T4 without blocking T5/T6.
- T12 depends on T2 and T4; T13 depends on T2; T16 embedding in share codes waits
  on T7.
- T17 waits on all non-deferred tasks.
