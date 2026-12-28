# GameUP PROGRESS

Updated: 2026-12-27

## Done

- [x] Baseline CLI implementation (Steps 1–4): ZIP tail/Central Directory parser
  with ZIP64 and `store`/`deflate`/`zstd` extraction, CRC32+size diff engine,
  pure byte-ranges-to-pieces mapper, lazy piece-selecting `TorrentReader` over
  libtorrent, atomic verified extraction, loopback seeder.
- [x] 7z/RAR clean full-reinstall fallback via external `7z` (no UnRAR library
  linked/bundled), staging directory swap, prefix filtering, change listing.
- [x] `install` command with `--force` non-empty-directory protection.
- [x] Disk-space display in plans (currently sums changed uncompressed bytes;
  correction specified in T1), archive/change sizes, torrent savings reporting.
- [x] Torrent `--force-reinstall`, filename-based ZIP detection avoiding extra
  piece 0 fetch, no look-ahead piece selection, `thiserror` in `lt.rs`.
- [x] Integration tests: 16 unit + 5 integration green, including real RAR
  fixture with system `rar` 7.30; release binary builds.
- [x] Real-data verification: `plan` on
  `/home/dill/Завантажене/Crime-Simulator-AnkerGames.zip` vs
  `/mnt/HDD500GB/Crime Simulator` (`--prefix "Crime Simulator/"`) reported 31
  modified, 260 unchanged, 0 new, 313 archive entries; read-only.
- [x] Git commits through `8d6dd88` on `master` (not pushed).
- [x] New-phase docs authored with `writing-for-agents`: `SPEC.md`, `PLAN.md`,
  `PROGRESS.md`, and `AGENTS.md` workflow/architecture rules.
- [x] T1 (C5) — net/peak disk accounting, default low-space block, and confirmed
  non-atomic low-space mode.
- [x] T2 (C4) — deletion warning/list, explicit confirmation, keep-selection for
  ZIP/reinstall, traversal protection, and optional `.gameup-manifest` mode.
- [x] T3 (C9/C11) — general target-folder terminology and automatic single-root
  archive prefix resolution for ZIP and 7z/RAR listings; explicit prefix wins,
  while root-level and multi-root layouts keep no prefix. Verified with non-game
  apply tests and a real 7z auto-prefix reinstall test.
- [x] T4 (C10/C6-C7 foundation) — public UI-agnostic plan/progress/result events,
  JSON settings round-trip, temporary guards, persistent deferred cleanup registry,
  and the `cleanup` action.
- [x] T5 slice — UI-independent TUI state/model layer (`src/tui/model.rs`) with
  headless transition tests (`tests/tui_model.rs`): menu, source/target/prefix
  forms, options (force reinstall, manifest, orphan deletion, low-space risk
  confirmation, DHT/LSD/peers), plan review with deletion keep-selection,
  confirmations (low-space, install replace, deletion, cleanup), completion
  prompt, working/result/cleanup/help/error screens; shared `format` module
  for human-readable sizes. Review fixes applied (install-replace path shows
  progress, PageUp/PageDown scroll equivalents, Ctrl/Alt keys never leak into
  text inputs).
- [x] T5 slice 6 — mouse control on the model: `set_size`/`regions()` hit-test
  layout (menu rows, source tabs, form input, option rows, plan lists,
  primary/secondary buttons, confirm-modal buttons), full `handle_mouse`
  (menu activation, tab switching, click-to-cursor, row select+toggle, plan
  row select+keep toggle, buttons, confirm answers, help wheel scroll),
  `TextInput::set_cursor`, shared `toggle_keep_row` and `cleanup_confirm`.
  Two pre-written slice-6 tests had unreachable setups (they started a
  second scenario from the Options screen / kept the Cleanup menu selection);
  fixed minimally to reach the screens they describe. 72 tests green.
- [x] T5 slice 7 — ratatui view + crossterm event loop + library-core workers
  and the bare `gameup` entry: `src/tui/view.rs` renders every screen from
  `model.regions()` only (menu, forms with caret, options checkboxes, working
  progress+log, plan lists with keep marks and disk rows, confirm modals with
  the C6 warning texts, result, completion prompt, cleanup, help, error,
  status/hint line); `HELP_LINES` in the model is the single documented
  source for keys/mouse/confirmations (C6 Ready). `src/tui/app.rs` runs the
  loop (raw mode + alt screen + mouse capture, restored on all exit paths
  incl. panics via a Drop guard; Resize→`set_size`; Ctrl+C quits outside a
  run), executes model commands with threads + `mpsc` (plan/run workers clone
  progress events into the channel), maps `RunRequest` onto core
  selective/reinstall options, checks the install target, loads/cleans the
  deferred registry, and manages the torrent `WorkDir` from plan until the
  completion choice (auto-cleaned when the flow is abandoned). Shared
  `lifecycle::cache_dir`/`deferred_cleanup_registry_path`/`WorkDir` and
  `AppSettings::default_path` replace duplicated path logic in the TUI;
  `main.rs` takes `Option<Command>` — no subcommand launches the TUI, CLI
  surface unchanged. Model additions: `HELP_LINES`, `text_cursor()`,
  `apply_error()`, PageUp/PageDown help scroll. Review fixes: plan-list
  header reserved in the hit-test contract (header clicks are no-ops, data
  rows start one row below the region top), form Continue/Back and Options
  Back buttons clickable (delegated to the Enter/Esc handlers so key and
  click behave identically), Enter on the completion prompt defers the work
  data (the safe "no", like the confirm dialogs), peers caret and click
  mapping share `peers_text_column()`, terminal restored on setup failure,
  defer errors state that the work data was removed, TorrentNonZip message
  matches the CLI text including the disk-space line. Headless tests: 15
  view render tests (TestBackend), 4 front-end glue tests, 29 model tests —
  96 tests green; clippy clean on new code including the tests.
- [x] T5 slice 8 — end-to-end pty tests and TUI docs. `tests/tui_pty.rs`
  spawns the real binary on a libc `openpty`/`fork` pseudo-terminal (80x24,
  `TERM`, controlling tty) and drives it with real key bytes: menu
  navigation and quit, a full update plan flow against a ZIP fixture built
  with the `zip` crate (no external tool, no silent skips), and a full
  torrent flow against a loopback seeder (C6 "exercised against a local
  archive AND a loopback torrent" is automated, not just documented).
  Fixtures are checked with a clean exit status; markers are single
  contiguous words because ratatui's diff skips unchanged cells with cursor
  moves, and the run is awaited via the result screen's title (the working
  log also contains a "written" line). `docs/tui-checklist.md` documents
  the keys, mouse controls, confirmations, and the manual local-archive and
  loopback-torrent checks (`gameup seed` + the Peers row); the README links
  to it and mentions the bare `gameup` entry. Final-review fixes: checklist
  and `HELP_LINES` corrected (Clean now answers `y` on the completion prompt
  — `Enter` there is the safe "no"; Esc ignored during a run; `j`/`k` only
  on the menu/options screens; planning is a step inside Update/Install, not
  a menu item), plan/run workers wrapped in `guard_worker` so a worker panic
  reaches the error screen instead of freezing the Working screen, duplicate
  settings/registry path helpers in `main.rs` replaced by the shared ones,
  and Ctrl+C-on-completion-prompt behavior documented. Bug found while
  writing the loopback test and fixed in `native/lt_shim.cpp`: a leech
  session reusing a `save_dir` that already held data hung forever because
  a paused torrent is never hash-checked — the zero-priority vector is now
  applied right after add (before resume), with the integration test
  `leech_session_on_existing_save_data_does_not_hang` guarding it. 103
  tests green; T5 (C6) complete.
- [x] Retro-fix slice (post-T5): the repo's own checks became a hard gate.
  Clippy baseline cleaned (24 warnings → zero; `cargo clippy --all-targets
  -- -D warnings` passes; auto-fixes reviewed by hand, plus manual fixes:
  `?` instead of let-else in `resolve_archive_prefix`, a `ProgressCallback`
  type alias, struct-update syntax in the manifest test, a named empty range
  in the pieces test). Added `.githooks/pre-commit` (clippy gate + `cargo
  test`), enabled per clone via `git config core.hooksPath .githooks`
  (documented in AGENTS.md). AGENTS.md gained the debugging rule: an
  end-to-end/pty timeout is first reproduced as a headless library-level
  test (the lesson from the save_dir hang hunt). `docs/tui-checklist.md`
  slimmed to the verification procedures with the in-app Help screen as the
  single source for keys/mouse/confirmations, removing the HELP_LINES
  duplication that drifted. New `CODING_STANDARDS.md` (read by the
  code-review Standards axis): silently skipped tests are coverage holes
  unless documented as intentional; fixtures come from library crates.
- [x] T6 slice 1 — GUI scaffolding: `egui`/`eframe` 0.38 dependency and the
  separate `gameup-gui` binary (bare `gameup` stays the TUI); GUI-owned
  headless state layer `src/gui/state.rs` (typed `MenuItem` menu with
  exhaustive activation dispatch, wrapping selection, Source/Cleanup
  screens, `back_to_main`, `GuiCommand::Quit`) and front-end glue
  `src/gui/app.rs` with a generic `spawn_worker`; the panic-to-error worker
  guard was extracted into a shared `src/worker.rs` used by both front-ends
  (review fix, replaces a verbatim copy from the TUI app); one-window
  eframe app rendering the menu with placeholder Source/Cleanup pages and a
  Back button. No in-app help screen (SPEC C7 updated accordingly); PLAN
  slice-1 wording clarified (concrete plan/run workers + progress channel
  land with slices 2–3). Tests: `tests/gui_state.rs` (6) + `tests/gui_app.rs`
  (4), headless, no display; smoke-run of the binary on a real display.
  113 tests green, clippy clean.
- [x] T6 slice 2 — GUI setup form, options, plan review, and shared flow.
  Extracted `src/flow.rs` (front-end-agnostic `Action`/`SourceMode`/
  `TargetState`/`RunRequest`/`PlanOutcome`/`RunOutcome` plus `plan_work`/
  `run_work`/`check_target`/`torrent_spec`/options mapping; re-exported from
  `tui::model` and `tui_app` tests import the moved helpers from `gameup::flow`)
  so the GUI never duplicates worker bodies; `FlowError` is a `thiserror`
  enum stringified only at the worker boundary. GUI state gained `Setup`,
  `Options`, `Working`, `Plan`, `Error`, and `Cleanup`/`Main` screens,
  `GuiOptions` (orphan deletion on by default per C4), form setters, required
  source/target validation, `request_plan`/`apply_target_check`/
  `answer_confirm`, `apply_plan_result` with `PlanView { outcome, keep }`,
  `toggle_keep`, and `GuiCommand::{Plan, TargetCheck}`/
  `GuiConfirm::InstallReplace`; the glue runs the plan worker through
  `flow::plan_work` + `spawn_worker`, drains results per frame, manages the
  torrent `WorkDir`, and drops stale work data on Main. eframe pages render
  Setup, Options (checkboxes, torrent DHT/LSD/peers, low-space warning,
  validation status), Working, Plan (summary, net/peak disk impact with
  free/total, changes, deletion keep checkboxes), the install-replace
  `egui::Modal`, and Error. Slice-2 decisions: the low-space risk modal,
  Run/deletion/cleanup confirmations, and full progress display land in
  slice 3 (PLAN slice wording updated); the slice-2 plan worker uses a no-op
  progress callback. Tests: 12 `gui_state` + 6 `gui_app` (including a
  headless plan-worker round trip against a ZIP fixture and TargetCheck
  commands) — 121 tests green, clippy clean.
- [x] T6 slice 3 — GUI execution: full working/progress screen with streamed
  `UpdateEvent` progress (status line, bar, current file, bounded log),
  low-space risk / deletion / cleanup confirmation modals, result screen,
  opt-in completion prompt for torrent work data (clean now or defer to the
  deferred-cleanup registry), cleanup screen listing deferred items with
  confirmed removal, and error handling; `GuiCommand` gained `Run`,
  `LoadCleanup`, `CleanupNow`, `CleanWorkNow`, `DeferWork`; GUI glue runs
  plan/run workers with progress, cleanup/work commands, work-dir lifecycle,
  pending-worker tracking for repaints, and loads the completion-prompt
  setting. Run requests carry the plan keep-selection and delete confirmation.
  Review fixes: shared `src/progress.rs` now owns `WorkingState`/`WorkPhase`/
  `ResultView`, event-to-log mapping, progress label/ratio, and result
  summaries used by both TUI and GUI (re-exported at the old paths);
  `lifecycle.rs` owns the registry load/cleanup/defer helpers used by both
  front-ends; `reset_form` preserves the persisted completion-prompt setting;
  completion/cleanup buttons disable while a cleanup worker is in flight.
  Tests: 8 `gui_state` + 2 `gui_app` added (headless ZIP plan+run round trip,
  low-space confirmation, deletion keep-selection confirmation, progress and
  result, completion prompt clean/defer, setting survival across form reset,
  cleanup listing/removal, error flow) — 131 tests green, clippy clean.
- [x] T6 slice 4 — GUI polish/docs and keyboard/mouse reachability. Rendering
  moved to library `src/gui/view.rs` (`GuiWindow::ui`) so the `gameup-gui`
  binary is a thin eframe wrapper and the real view runs headlessly under
  `egui::Context`. Added keyboard controls on top of egui's built-in Tab
  focus + Space/Enter activation: menu Up/Down + Enter/Space, Esc back on
  Setup/Options/Plan/Cleanup/Error, Enter/Space dismiss on Result, safe
  "Keep for later" on CompletionPrompt, modal confirm-button focus with
  Enter accept and Esc/backdrop cancel. New headless `tests/gui_view.rs`
  (11 tests) drives the real view with synthetic mouse clicks, typing, Tab,
  arrows, Enter/Space/Esc across menu, setup form, options, low-space modal,
  plan keep-selection/deletion modal, result, error, completion prompt, and
  cleanup cancellation. `tests/gui_app.rs` gained a real loopback-seeder
  torrent plan+run round trip (9 glue tests). `docs/gui-checklist.md`
  documents controls/confirmations and manual local-archive + loopback-torrent
  procedures; README links it. This headless environment had no display, so
  the real-window manual smoke could not be rerun here; the same view and
  engine were exercised automatically headlessly. 145 tests green, clippy
  clean. Committed as `dbec823`.
- [x] T7 slices 1–3 — P2P folder sharing and surfaces. Core folder-share
  torrent, share-code encode/decode/fingerprint validation, metadata fetch, and
  receiver selective piece hashing/atomic writes/C4/C5/manifest handling
  (committed in `d56368d` and `253d6eb`). Slice 3 adds surfaces: CLI `share`
  (folder, repeatable `--exclude`, `--port`, `--peer-ip`, `--dht`, `--lsd`,
  `--no-seed`, `--output`) and `--share-code` receiver source for
  `plan`/`update`/`install`; TUI and GUI Share pages with default-all-selected
  exclusion tree, copyable share code, info-hash, peer address, SHA-256
  fingerprint, and live seeding status, plus a share-code receiver source
  mode (TUI now also exposes DHT/LSD/extra peers for share-code sources). Fixes
  from review: TUI share-tree scroll/hit-testing maps visible rows correctly,
  long share codes wrap in TUI/GUI instead of clipping, CLI share-code plan
  and result print once, `--torrent` help no longer advertises share codes,
  libtorrent state is shown as a readable label, and the folder walker is
  shared between the tree and torrent builder. Tests: new share tree/session/
  CLI two-process/flow tests and TUI/GUI share state/view tests; 162 tests
  green, clippy clean.

- [x] T12 (C16) — optional opt-in rollback history: `src/history.rs` stores
  per-target snapshots under `<cache>/gameup/history/` only when enabled via
  `--history` (off by default; also a TUI/GUI option and saved profile field),
  backing up replaced/deleted files plus the optional manifest for
  selective/share updates (and removing newly added files on rollback) or the
  whole previous tree (files and directories) for clean reinstall. Plans expose
  projected history bytes (CLI/TUI/GUI) and the disk budget includes history
  bytes on the target filesystem; disabled capture writes nothing. Rollback is
  atomic after pre-validating every saved path/backup, preserves file
  permissions, and rejects traversal before touching the target. CLI `history
  [--target-dir DIR] [--clear]` reports stored bytes and removes only valid
  entries; `rollback --target-dir DIR` restores the previous version.
  Integration/unit tests cover disabled no-artifacts, plan cost/budget,
  selective/manifest/reinstall rollback, permissions, cleanup byte reporting,
  lookalike-entry safety, traversal rejection, and CLI end-to-end.
  README/AGENTS updated. All tests green, clippy clean.

## Agreed decisions

- [x] C4 deletion policy: default warning + exact list of local files absent
  from the new archive, then delete all after confirmation; user can choose
  files to keep; manifest optional extra mode, not default.
- [x] C5 disk-space policy: default A (atomic, show net permanent change and
  temporary peak, block below peak); optional C with explicit risk warning for
  low free space (replace in place, non-atomic).
- [x] Optional features accepted: auto-prefix, `verify`, resume, transfer
  limits, profiles/library, multi-volume archives, `doctor`/logs, SHA-256
  verification; rollback history and include/exclude filters are optional-only
  with warnings/disk-cost display.
- [x] Lightweight default resource behavior: no rollback copies/persistent
  caches/large logs unless explicitly enabled; temp/work data cleaned after
  success; optional completion prompt to clean caches now or defer until user
  checks the game and clean later.
- [x] Interface priority: TUI primary, then GUI, then plain CLI; all call the
  shared library core directly (no UI shells out to CLI scripts).
- [x] P2P transport: option A — reuse BitTorrent engine with simple share code
  (name, magnet/info-hash, sender IP:port, SHA-256) over direct ZeroTier/LAN
  peers; DHT/public tracker optional for internet. Folder sharing with
  default-all-selected file/folder exclusions added to C8/T7.
- [x] Folder-sharing implementation mode: option A — share the selected folder
  directly as one multi-file torrent (no temporary snapshot/delta archive);
  excluded entries omitted from the torrent; receiver computes local piece
  hashes against the metadata layout and downloads only differing pieces;
  deletion list comes from the torrent file list.
- [x] TUI stack and input: `ratatui` + `crossterm` with UI-independent
  state/model layer for headless tests; keyboard-primary with mouse support
  (clicks, selections, scrolling) and keyboard equivalents for every mouse
  action.
- [x] GUI stack: `egui`/`eframe` native Rust as a separate `gameup-gui`
  binary; GUI-owned headless state layer reusing the core commands/workers
  (not the TUI model); one window with page-style screens and egui modal
  confirmation dialogs; no in-app help screen (the checklist doc carries
  procedure docs); mouse and keyboard input; headless state tests.
- [x] Share code format (2026-12-19): one-line
  `gameup://share/1/<base64url(json)>` carrying name, v1 info-hash (hex),
  sender `IP:port`, and SHA-256 of the bencoded info dictionary; UI shows each
  field separately; receiver validates the fingerprint before changing the
  target.

- [x] T7 slice 4 — sharing docs: `docs/zerotier-walkthrough.md` covers the
  two-machine ZeroTier setup, managed IPs, host-firewall rules for TCP 6881,
  CLI/TUI/GUI sender and receiver steps, single-archive sharing, and
  troubleshooting; TUI/GUI checklists gained folder-share and share-code
  receiver checks; README documents `share`, `--share-code`, the share-code
  payload/fingerprint behavior, and links the walkthrough. T7 (C8) complete.

- [x] T8 — integrity verification and repair (C12): `verify` compares the
  installed target against a local archive, torrent, or share code and reports
  missing/size/CRC/content mismatches without modifying files. `--repair`
  applies only missing/modified files through the existing selective ZIP or
  7z/RAR fallback pipeline (fallback keeps unrelated local files), then
  verifies again. CLI `verify [--repair]`, TUI **Verify** flow, and GUI
  **Verify** flow expose it with tests covering detection, selective repair,
  clean reports, and UI state/view glue.

- [x] T9 (C13) — opt-in resume for interrupted torrent updates:
  `src/resume.rs` stores a per-info-hash state file as a sibling of the partial
  archive directory under `<cache>/gameup/resume/` (validated keys/paths, so a
  torrent file named `state.json` cannot collide); `torrent` sessions reuse
  the saved pieces (libtorrent's sparse file), check cooperative cancellation
  during metadata wait and piece reads, and report remaining resume cache size;
  `update`/`install` gained `--resume` (conflicts with `--discard-resume`) and
  `--discard-resume`; a later run without flags prints an offer showing saved
  bytes and how to continue or discard. Successful selective/reinstall updates
  remove the resume data directory and state file; failed full-download temp
  files are cleaned; `plan`/`verify` never persist resume state. Tests: 7
  loopback/session tests proving pre-cancelled open cleanup, interrupt→resume
  rewriting all changed entries while requesting fewer pieces, successful
  cleanup, explicit/option discard forcing a fresh full download, auto-path
  resume+cleanup, and forced-reinstall cleanup with temp-file check, plus
  parser/state-collision/traversal unit tests. README and AGENTS architecture
  updated.

- [x] T10 (C14) — configurable transfer limits and network settings:
  `AppSettings` persists `download_limit_kib`, `upload_limit_kib`,
  `max_connections`, and `listen_port` with backward-compatible defaults;
  `TorrentConfig`/`TorrentReader`, `Seeder`, and share sessions pass them to a
  new `NetworkLimits` FFI/shim surface. The shim reads back effective values
  (`configured_network`) and applies rate/connection limits to libtorrent's
  local peer class as well, so loopback/LAN transfers are throttled instead of
  bypassing limits. CLI `--download-limit`, `--upload-limit`,
  `--max-connections`, and `--listen-port` override settings for
  update/install/plan/verify/seed/share; TUI and GUI options load the settings
  defaults and expose editable network rows/fields (share uses settings
  defaults). Tests: settings round-trip/legacy defaults, shim readback,
  throttled loopback reader-download and seeder-upload transfers, CLI
  settings throttle plus `--download-limit` override, CLI resolution unit
  tests, and TUI/GUI state/view exposure. README and checklists updated.

- [x] T11 (C15) — saved profiles/library: `src/profile.rs` persists named
  target directories, source descriptors (local archive, torrent/magnet, or
  share code), optional prefix, and update/network options in
  `<config>/gameup/profiles.json` (written only on explicit save). Path and
  share-code validation reports missing/not-file/not-directory entries
  safely. CLI `profile save/list/remove/plan/update/verify [--repair]`; TUI
  **Profiles** menu and GUI **Profiles** page list saved entries, load one
  into the form for update, and expose verify (`v` / **Verify**). Tests cover
  full persistence round-trip, legacy/missing/corrupt storage, invalid/missing
  path reporting, CLI profile launch, and TUI/GUI state/view flow to the
  plan/update/verify commands. README and checklists updated. T11 complete.

- [x] T13 (C17) — optional include/exclude filters: `src/filter.rs` defines
  opt-in `FilterOptions` (off by default), glob validation/matching (`*`/`?`
  within a segment, `**` across segments, character classes), plan description,
  and partial-install warning. Selective ZIP update/manifest/verify and
  reinstall apply filters; diff keeps filtered archive entries in the expected
  set so existing local files are never orphan-deleted, and clean reinstall
  removes excluded staging files/directories while preserving excluded local
  files across the swap. CLI adds repeatable `--include`/`--exclude` (also on
  `profile save`), rejects filters for share-code sources, and shows the
  effective filter plus warning in plans; TUI/GUI options expose the fields and
  plans display the warning. Tests cover included/excluded application, exclude
  precedence, deletion safety, manifest/verify behavior, reinstall filtering,
  CLI validation/share rejection, profile round-trip/validation, and TUI/GUI
  plan/options exposure. Review fixes: reinstall filter cleanup removes only
  filtered files and directories not needed by allowed files or allowed empty
  directories (no pruning of allowed dirs), filtered-preserved local files
  (including symlinks) are reported as kept and preserved in low-space mode,
  and SPEC/README document the share-code rejection and `dir/**` semantics.
  README and checklists updated. T13 complete.

- [x] T14 (C18) — numbered 7z/RAR volume sets are detected and checked before
  7-Zip listing/extraction; gaps in a discovered numbered set produce an explicit
  missing-volume error. `.rar.001`/`.7z.001` name hints reach the reinstall path,
  split `.zNNN`/`.zip.NNN` ZIP volumes are rejected clearly because selective
  splitting is not supported here. Tests include a real 32 KiB split 7z fixture,
  missing-volume unit coverage, and split-ZIP format rejection. T14 complete.

- [x] T15 (C19) — `doctor` diagnostics report pass/warn/fail for 7-Zip/RAR,
  current-directory permissions, filesystem free/total space, and network listen
  port; `--archive PATH` adds explicit archive readability; `--log FILE` writes an
  opt-in readable log, while default runs create no log. CLI and library unit
  tests cover default output, opt-in logging, missing archives, formatting, and
  failure reporting.

- [x] T16 (C20) — SHA-256 fingerprint computation and verification:
  `native/lt_shim.cpp` adds streaming `lt_sha256_file_hex` over libtorrent's
  `lt::hasher256` (zero new dependencies), wrapped by `src/lt.rs` and
  `src/fingerprint.rs` (`normalize_sha256`, `compute_file_sha256`,
  `verify_sha256_match`, `verify_file_sha256`). `flow::plan_work`,
  `flow::run_work`, and `flow::verify_work` compute/display archive fingerprints
  and verify `expected_sha256` before planning, extracting, or modifying the
  target (also checking share-code fingerprints; rejecting `--sha256` on
  torrent sources). CLI adds `--sha256 <HEX>` to `plan`/`update`/`install`/
  `verify` and prints `SHA-256 fingerprint: <hex>` in `plan`; TUI and GUI plan
  screens display the fingerprint for selective, reinstall, and share plans.
  Tests: `src/fingerprint.rs` unit tests, `tests/fingerprint.rs` (known vectors,
  flow match/mismatch before target change, CLI plan/mismatch), plus TUI/GUI
  view assertions. Full `cargo clippy --all-targets -- -D warnings` and
  `cargo test` pass.

- [x] T17 — release hardening and docs: fixed `doctor::executable_works`
  (found while running the release `doctor` smoke check: bare `7z`/`7zz`/`7za`
  names failed `Path::is_file()` instead of searching `PATH`), added a
  regression test, verified `cargo clippy --all-targets -- -D warnings` clean,
  `cargo test` green, `cargo build --release` builds
  `target/release/gameup` and `target/release/gameup-gui`, and `gameup doctor`
  now reports `PASS 7-Zip/RAR` (note: the earlier real-data paths
  `/home/dill/Завантажене/Crime-Simulator-AnkerGames.zip` and
  `/mnt/HDD500GB/Crime Simulator` were not present/accessible in this
  environment). Updated `README.md` (C4 deletion summary, C20 `--sha256`),
  `AGENTS.md` (full module architecture and target-root invariant), `PLAN.md`
  (T15/T17 checkmarks and Complete status), `SPEC.md` (Complete status and
  typo fix), and `src/lib.rs` doc comment.
- [x] P1 — T18–T20 (C21–C22): completed balanced TUI/GUI styling and the
  shared built-in picker. The graphite + warm-amber palette now has accessible
  muted-text contrast; TUI main-menu content is centered while existing hit
  regions remain active; GUI window sizing and layout are balanced. The
  pure-Rust picker supports live case-insensitive substring filtering,
  directories-first sorting, file sizes only (directory sizes are not
  recursively calculated), parent navigation, hidden files, archive/torrent/
  folder modes,
  and numbered-volume hints. TUI has Browse buttons plus `Ctrl+O`; GUI has
  Browse buttons on Setup and Share. Headless tests cover filtering, selection,
  cancellation, keyboard and mouse controls. Updated `README.md`,
  `AGENTS.md`, and both UI checklists. Verification: full `cargo test` passes;
  `cargo clippy --all-targets -- -D warnings` passes.

## In progress

- None — P0.1 and T1–T20 are complete.

## Next

- Optional follow-up: rerun a real-data `plan`/`update` check when the real
  archive and target paths are available.

## Blocked / Open questions

- None. All planned tasks are complete.
