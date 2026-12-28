# Architecture

GameUP is a Rust application whose library crate implements one selective
update/install core. The TUI, GUI, and CLI are thin front-ends over that core;
none of them spawns another front-end or shells out to `gameup` commands
(SPEC interface priority: TUI first, then GUI, then CLI).

Related documents: [development.md](development.md),
[release.md](release.md), [maintenance.md](maintenance.md), and
[SPEC.md](../SPEC.md).

## System overview

```text
                         +---------------------------+
                         |  Front-ends (binaries)    |
                         |  gameup (TUI + clap CLI)  |
                         |  gameup-gui (eframe)      |
                         +-------------+-------------+
                                       |
                  RunRequest / flow requests (flow.rs, progress.rs, worker.rs)
                                       |
        +------------------------------+------------------------------+
        |                              |                              |
  Local archive source         Torrent source                 Folder share receiver
  ziparch/diff/updater         torrent/lt (libtorrent FFI)    share/ (metadata + staging)
        |                              |                              |
        +------------------------------+------------------------------+
                                       |
            Selective ZIP pipeline  |  7z/RAR clean reinstall pipeline
            (updater/, diff.rs)     |  (reinstall/ via external 7z)
                                       |
                    Optional layers: filters, manifest, disk budget,
                    rollback history, resume, deferred cleanup
```

The library exposes modules from [src/lib.rs](../src/lib.rs); the native C++
shim in [native/lt_shim.cpp](../native/lt_shim.cpp) is compiled by
[build.rs](../build.rs) and linked against system `libtorrent-rasterbar`.

## Core data flows

### 1. ZIP selective plan and update

1. `ziparch` reads only the archive tail (End of Central Directory, ZIP64
   locator/EOCD when present, Central Directory records) to build entries and
   byte spans. Local file headers are resolved lazily; stored, deflate, and
   zstd (method 93 and legacy method 12) entries are supported. Unsafe or
   escaping entry paths and solid archives are rejected for selective work.
2. `diff` walks the target folder, computes CRC32 and size for existing files,
   auto-detects a single archive root prefix when none is explicit, and
   produces changed entries plus the local-file delete/keep list. With filters
   active, non-matching archive entries are skipped and matching local files
   are preserved.
3. `disk` computes net permanent change, temporary atomic peak, and low-space
   peak, including torrent work bytes on the target filesystem. Default mode
   blocks when free space is below the peak; `--low-space` requires
   `--confirm-low-space-risk`.
4. `updater` streams each changed entry through a sibling temporary file
   (`.<name>.gameup.tmp`, or `.<name>.<pid>.<id>.gameup.tmp` if taken),
   verifies size and CRC32, flushes/syncs, then renames into place. On failure
   the temp file is removed and the existing file is untouched. Deletion of
   absent local files happens only after writes succeed and requires
   `--confirm-delete` unless every orphan is kept; `--keep` preserves paths.
5. Optional `manifest` records owned files in `<target>/.gameup-manifest`.
   Optional `history` captures replaced/deleted files before a run. Torrent
   reads occur only for bytes actually requested, through `TorrentReader`.

### 2. 7z/RAR and forced clean reinstall

`reinstall::detect_format` identifies ZIP, 7z, or RAR from magic bytes with a
filename-extension fallback, and rejects split ZIP volumes. Reinstall is used
for 7z/RAR and for `--force-reinstall` (also when installing a ZIP with
`install --force`). It lists the archive with external 7-Zip, diffs it against
the target, checks disk budget/deletions, extracts into a sibling staging
directory, and swaps the staged tree into place only after extraction succeeds.
A failed extraction leaves the previous target intact. Previous trees can be
captured by opt-in history for rollback.

### 3. BitTorrent sources

`lt` wraps libtorrent through the C ABI shim: sessions, metadata, piece
priorities, reads, hashing, seeding, limits, and torrent creation. `torrent`
provides `TorrentReader` (`Read + Seek`) over the single-file archive torrent,
fetching lazily: only pieces overlapping bytes read are selected. Metadata
loads from `.torrent` bytes or a magnet URI (HTTP(S) URLs are not fetched
directly), with an explicit timeout (default 600 s). `pieces` maps byte ranges
to piece indices. `seeder`/`create_torrent`-style functions support local
sharing; `resume` optionally stores partial pieces keyed by the v1 info-hash.

### 4. Direct folder sharing and share-code receive

The sender builds one multi-file torrent directly from a folder's selected
files; excluded files/folders are omitted from the torrent. The share code is
`gameup://share/1/<base64url-no-pad JSON>` carrying name, 40-hex v1 info-hash,
peer `IP:port`, and the 64-hex SHA-256 of the torrent info dictionary. The
receiver fetches metadata from the named peer, validates both the info-hash and
SHA-256 before touching the target, compares local files against the shared
piece layout, downloads only differing pieces into operation-private staging,
re-verifies changed local pieces, writes changed files via sibling temp+rename,
and applies the C4 deletion policy from the torrent file list. Symlinked or
non-directory parent paths are rejected, and include/exclude filters are not
supported for share-code sources.

### 5. Verification and repair

`verify` compares the installed target with an archive, torrent, or share code
and reports `MISSING`, `SIZE`, `CRC`, or shared-layout `CONTENT` problems.
Repair reuses the selective/host-archive/fallback pipelines, never deletes
unrelated local files, and verifies again after repair.

### 6. Front-end flow layer

`flow` defines `Action`, `SourceMode`, `TargetState`, `RunRequest`,
`PlanOutcome`, `RunOutcome`, and the shared `plan_work`, `run_work`,
`verify_work`, `repair_verify_work`, and share preparation/run bodies. `progress`
converts `UpdateEvent`s into a UI-neutral `WorkingState` and result summaries.
`worker::guard_worker` catches worker panics and returns an error string so a
front-end thread cannot freeze the UI. `picker` is the shared pure-Rust
file/folder browser state (modes: archives, torrents, directories; live filter,
directories-first sorting, sizes for files only, no recursive directory sizes).
Both UIs load network defaults from `settings` and list/load saved `profile`
data; the TUI owns its state in `tui::model` and executes returned `Command`s
in `tui::app`; the GUI keeps pure screen/state transitions in `gui::state` and
worker/glue execution in `gui::app`.

## Complete source map

Every Rust source file under `src/` is listed below.

| Path | Responsibility |
| --- | --- |
| [`src/lib.rs`](../src/lib.rs) | Library crate root and public module exports. |
| [`src/main.rs`](../src/main.rs) | Thin `gameup` binary entry point: declares `cli` and calls `cli::run()`. |
| [`src/cli/mod.rs`](../src/cli/mod.rs) | CLI module root and subcommand dispatch; bare `gameup` starts the TUI. |
| [`src/cli/args.rs`](../src/cli/args.rs) | `clap` parser structs and enums for `plan`, `update`, `install`, `verify`, `create-torrent`, `seed`, `share`, `cleanup`, `history`, `rollback`, `profile`, and `doctor`. |
| [`src/cli/common.rs`](../src/cli/common.rs) | Shared CLI settings/network resolution, torrent config, resume notice, and temporary work-directory guard. |
| [`src/cli/target.rs`](../src/cli/target.rs) | Shared CLI target option builders (selective/reinstall/share/filter/history/disk/network), source checks, and expected SHA-256 verification. |
| [`src/cli/output.rs`](../src/cli/output.rs) | CLI printing of plans, update/reinstall events, reports, verification results, share info/plans/reports, and progress callbacks. |
| [`src/cli/plan.rs`](../src/cli/plan.rs) | `plan` command handler for archives, torrents, and share codes. |
| [`src/cli/update.rs`](../src/cli/update.rs) | `update` and `install` command handlers. |
| [`src/cli/verify.rs`](../src/cli/verify.rs) | `verify` command handler and repair flow. |
| [`src/cli/share.rs`](../src/cli/share.rs) | `share` command handler and share-code receiver helper. |
| [`src/cli/torrent.rs`](../src/cli/torrent.rs) | `create-torrent` and `seed` command handlers. |
| [`src/cli/history.rs`](../src/cli/history.rs) | `history` and `rollback` command handlers. |
| [`src/cli/cleanup.rs`](../src/cli/cleanup.rs) | `cleanup` command handler for deferred temporary work data. |
| [`src/cli/profile.rs`](../src/cli/profile.rs) | `profile` save/list/remove/plan/update/verify command handlers. |
| [`src/cli/doctor.rs`](../src/cli/doctor.rs) | `doctor` diagnostics command handler and optional log writing. |
| [`src/bin/gameup-gui.rs`](../src/bin/gameup-gui.rs) | Desktop GUI binary entry point using `eframe`. |
| [`src/ziparch/mod.rs`](../src/ziparch/mod.rs) | ZIP public types, errors, constants, eager archive opening, and tests. |
| [`src/ziparch/parser.rs`](../src/ziparch/parser.rs) | ZIP/ZIP64 tail/EOCD and Central Directory parsing, byte-span mapping, and little-endian helpers. |
| [`src/ziparch/extract.rs`](../src/ziparch/extract.rs) | Lazy local header resolution, streaming verified extraction (store/deflate/zstd), and solid-archive rejection. |
| [`src/diff.rs`](../src/diff.rs) | Local folder vs archive diff (uncompressed size + CRC32), prefix auto-detection, deletion/keep list, safety checks, optional manifest construction. |
| [`src/pieces.rs`](../src/pieces.rs) | Pure byte-range to torrent piece-index mapping. |
| [`src/torrent/mod.rs`](../src/torrent/mod.rs) | Torrent public errors/config/source types, free-port/torrent-creation helpers, and re-exports. |
| [`src/torrent/fetcher.rs`](../src/torrent/fetcher.rs) | Lazy per-piece selection, request priority management, waiting, bounded caching, and status reads. |
| [`src/torrent/reader.rs`](../src/torrent/reader.rs) | `TorrentReader` lazy `Read + Seek` source, single-file metadata checks, resume setup, and transfer accounting. |
| [`src/torrent/seeder.rs`](../src/torrent/seeder.rs) | Local torrent seeder sessions and limits. |
| [`src/lt/mod.rs`](../src/lt/mod.rs) | Libtorrent C ABI declarations, public error/status/event/network types, FFI string helpers, and tests. |
| [`src/lt/session.rs`](../src/lt/session.rs) | Safe `LtSession` wrapper for torrent/magnet addition, piece priorities/reads, status, events, and pause/resume. |
| [`src/lt/tools.rs`](../src/lt/tools.rs) | Torrent creation, metadata info-hash/fingerprint/shape/piece hashing, and SHA-1/SHA-256 helpers. |
| [`src/updater/mod.rs`](../src/updater/mod.rs) | Selective update public types, progress events, option/report structures, and re-exports. |
| [`src/updater/plan.rs`](../src/updater/plan.rs) | Manifest-to-plan conversion, archive preparation, disk/history accounting, and safe orphan deletion. |
| [`src/updater/update.rs`](../src/updater/update.rs) | Selective update execution for local readers and torrent sources, resume handling, and event emission. |
| [`src/updater/atomic.rs`](../src/updater/atomic.rs) | Collision-safe sibling temporary files, atomic verified entry writes, and empty-directory cleanup. |
| [`src/updater/auto.rs`](../src/updater/auto.rs) | Torrent update strategy selection: selective ZIP or full download plus reinstall. |
| [`src/reinstall/mod.rs`](../src/reinstall/mod.rs) | Reinstall public format/error/options/report types and re-exports. |
| [`src/reinstall/format.rs`](../src/reinstall/format.rs) | Archive format/magic/extension detection, numbered multi-volume checks, and external 7-Zip invocation helpers. |
| [`src/reinstall/list.rs`](../src/reinstall/list.rs) | 7-Zip `-slt` listing and entry conversion/prefix normalization. |
| [`src/reinstall/plan.rs`](../src/reinstall/plan.rs) | Reinstall listing/diff and disk/history planning. |
| [`src/reinstall/apply.rs`](../src/reinstall/apply.rs) | Staging extraction, kept-file preservation, filtered entries, and atomic target swap. |
| [`src/share/mod.rs`](../src/share/mod.rs) | Share public types, errors, options, reports, and re-exports. |
| [`src/share/code.rs`](../src/share/code.rs) | Share code encoding, decoding, and identity verification. |
| [`src/share/sender.rs`](../src/share/sender.rs) | Folder share sender: torrent building, folder walk, listing, and peer resolution. |
| [`src/share/metadata.rs`](../src/share/metadata.rs) | Share session metadata retrieval, validation, and fingerprint checks. |
| [`src/share/planning.rs`](../src/share/planning.rs) | Receiver planning: local piece hashing, change detection, and disk budgeting. |
| [`src/share/receiver.rs`](../src/share/receiver.rs) | Share receiver: verified piece access, atomic file writes, deletions, and reports. |
| [`src/verify.rs`](../src/verify.rs) | Integrity verification reports and selective/fallback repair orchestration. |
| [`src/resume.rs`](../src/resume.rs) | Opt-in resume state keyed by v1 info-hash and partial archive storage. |
| [`src/filter.rs`](../src/filter.rs) | Opt-in include/exclude glob validation, matching, description, and partial-install warning. |
| [`src/history/mod.rs`](../src/history/mod.rs) | History public state/report/options types, errors, and re-exports. |
| [`src/history/store.rs`](../src/history/store.rs) | Target-keyed storage paths, state validation/read, atomic temp writes, and capture installation. |
| [`src/history/capture.rs`](../src/history/capture.rs) | Selective/reinstall capture previews and snapshots. |
| [`src/history/cleanup.rs`](../src/history/cleanup.rs) | Entry lookup, listing, size accounting, and cleanup. |
| [`src/history/rollback.rs`](../src/history/rollback.rs) | Validated atomic rollback for selective updates and full reinstalls with permission preservation. |
| [`src/disk.rs`](../src/disk.rs) | Disk space queries, net/atomic-peak/low-space accounting, budget and low-space risk checks, same-filesystem detection. |
| [`src/manifest.rs`](../src/manifest.rs) | Optional `.gameup-manifest` load/save/remove and entry validation. |
| [`src/fingerprint.rs`](../src/fingerprint.rs) | SHA-256 normalization, file hashing, and expected-hash verification. |
| [`src/format.rs`](../src/format.rs) | Human-readable signed/unsigned byte formatting. |
| [`src/settings.rs`](../src/settings.rs) | Persisted app/network settings and per-user config directory resolution. |
| [`src/profile.rs`](../src/profile.rs) | Named profile store (`profiles.json`), source descriptors, options, path validation. |
| [`src/lifecycle.rs`](../src/lifecycle.rs) | Cache directory, temporary guards, deferred-cleanup registry, cleanup reports, completion prompt choice. |
| [`src/doctor.rs`](../src/doctor.rs) | Environment diagnostics (7-Zip, permissions, disk, network port, optional archive) and report formatting. |
| [`src/flow.rs`](../src/flow.rs) | Front-end-agnostic request/outcome types and plan/run/verify/share worker bodies, target checks, shared option mapping. |
| [`src/progress.rs`](../src/progress.rs) | UI-neutral working state from update events and result view summaries. |
| [`src/worker.rs`](../src/worker.rs) | Panic guard for front-end worker threads. |
| [`src/picker.rs`](../src/picker.rs) | Shared pure-Rust file/folder picker state, filtering, sorting, and navigation. |
| [`src/fsutil.rs`](../src/fsutil.rs) | Private shared filesystem helper for removing files, symlinks, or real directories with missing-path tolerance. |
| [`src/tui/mod.rs`](../src/tui/mod.rs) | TUI module exports. |
| [`src/tui/app/mod.rs`](../src/tui/app/mod.rs) | Crossterm event loop, worker-result feeding, command execution, clipboard and quit handling. |
| [`src/tui/app/terminal.rs`](../src/tui/app/terminal.rs) | Raw-mode/alternate-screen/mouse-capture setup and drop guard. |
| [`src/tui/app/workers.rs`](../src/tui/app/workers.rs) | Worker-thread spawning, progress channel plumbing, and work-dir/share-stop glue. |
| [`src/tui/model/mod.rs`](../src/tui/model/mod.rs) | I/O-free TUI state types, help text, core fields/getters, and submodule root. |
| [`src/tui/model/flow.rs`](../src/tui/model/flow.rs) | Top-level key dispatch, confirmations, cleanup, target checks, and worker results. |
| [`src/tui/model/forms.rs`](../src/tui/model/forms.rs) | Main menu, profiles, source/target/prefix/share-folder forms, and form reset. |
| [`src/tui/model/input.rs`](../src/tui/model/input.rs) | Single-line text input state and key-editing helpers. |
| [`src/tui/model/mouse.rs`](../src/tui/model/mouse.rs) | Mouse hit-testing, clicks, scrolling, and modal/picker pointer handling. |
| [`src/tui/model/options.rs`](../src/tui/model/options.rs) | Option rows, network inputs, parsing, and options-screen key handling. |
| [`src/tui/model/picker.rs`](../src/tui/model/picker.rs) | Built-in file/folder picker overlay state transitions. |
| [`src/tui/model/plan.rs`](../src/tui/model/plan.rs) | Plan-screen transitions, deletion keep-selection, and run-request building. |
| [`src/tui/model/regions.rs`](../src/tui/model/regions.rs) | Terminal size and model-derived mouse hit regions. |
| [`src/tui/model/share.rs`](../src/tui/model/share.rs) | Folder-share exclusion tree, share status screen, and share updates. |
| [`src/tui/model/verify.rs`](../src/tui/model/verify.rs) | Verification report state and repair transitions. |
| [`src/tui/view/mod.rs`](../src/tui/view/mod.rs) | Ratatui frame dispatch and shared model imports. |
| [`src/tui/view/common.rs`](../src/tui/view/common.rs) | Shared header, row/button, status, hint, and confirmation rendering. |
| [`src/tui/view/forms.rs`](../src/tui/view/forms.rs) | Rendering for menu, forms, options, profiles, and share folder screens. |
| [`src/tui/view/flow.rs`](../src/tui/view/flow.rs) | Rendering for working, plan, result, verify, share, cleanup, help, picker, and errors. |
| [`src/tui/theme.rs`](../src/tui/theme.rs) | Graphite/warm-amber TUI palette and styles. |
| [`src/gui/mod.rs`](../src/gui/mod.rs) | GUI module exports. |
| [`src/gui/app/mod.rs`](../src/gui/app/mod.rs) | GuiApp state, worker channel, command execution, feeding worker results, and picker destination types. |
| [`src/gui/app/picker.rs`](../src/gui/app/picker.rs) | Built-in picker overlay state and destination routing. |
| [`src/gui/app/workers.rs`](../src/gui/app/workers.rs) | Worker-thread spawning, progress callbacks, and pending-worker accounting. |
| [`src/gui/state/mod.rs`](../src/gui/state/mod.rs) | Pure GUI screen/state types, options, confirmations, commands, and core accessors. |
| [`src/gui/state/setup.rs`](../src/gui/state/setup.rs) | Menu, setup form, profiles, options, confirmations, and navigation transitions. |
| [`src/gui/state/share.rs`](../src/gui/state/share.rs) | Folder-share state transitions. |
| [`src/gui/state/plan.rs`](../src/gui/state/plan.rs) | Planning, running, deletion selection, and request building. |
| [`src/gui/state/flow.rs`](../src/gui/state/flow.rs) | Working, result, verify, cleanup, and error transitions. |
| [`src/gui/view/mod.rs`](../src/gui/view/mod.rs) | Egui window wrapper, frame dispatch, theming, and page/modal orchestration. |
| [`src/gui/view/keys.rs`](../src/gui/view/keys.rs) | Screen-level keyboard controls and command dispatch. |
| [`src/gui/view/menu.rs`](../src/gui/view/menu.rs) | Menu, setup, profiles, and options page rendering. |
| [`src/gui/view/plan.rs`](../src/gui/view/plan.rs) | Working, plan, verify, result, completion, cleanup, and error page rendering. |
| [`src/gui/view/share.rs`](../src/gui/view/share.rs) | Share folder, exclusion tree, and share status page rendering. |
| [`src/gui/view/modals.rs`](../src/gui/view/modals.rs) | Picker and confirmation modal rendering. |
| [`src/gui/view/widgets.rs`](../src/gui/view/widgets.rs) | Reusable rendering widgets and cards. |
| [`src/gui/theme.rs`](../src/gui/theme.rs) | Graphite/warm-amber egui palette and frame helpers. |

Supporting repository files: [build.rs](../build.rs),
[native/lt_shim.cpp](../native/lt_shim.cpp),
[native/lt_shim.h](../native/lt_shim.h),
[packaging/linux/build-packages.sh](../packaging/linux/build-packages.sh),
[packaging/arch/build-in-container.sh](../packaging/arch/build-in-container.sh),
[packaging/rpm/gameup.spec.in](../packaging/rpm/gameup.spec.in),
[packaging/arch/PKGBUILD.in](../packaging/arch/PKGBUILD.in),
[packaging/linux/gameup.desktop](../packaging/linux/gameup.desktop),
[.github/workflows/release.yml](../.github/workflows/release.yml),
[Cargo.toml](../Cargo.toml), and the integration/contract tests under
[tests/](../tests).

## Invariants and safety rules

- Selective updates are ZIP-only. Changed entries come from the Central
  Directory parsed from the archive tail; compressed spans map to torrent pieces
  and unselected pieces stay at priority 0. Piece selection lives in `torrent`.
- Change detection downloads a file only when it is missing locally, its
  uncompressed size differs, or its CRC32 differs.
- Default replacement is atomic: sibling temp file, verify size + CRC32,
  sync, rename. Failures remove the temp and preserve the old file. Corrupt
  pieces or mismatches fail loudly. Low-space mode is explicitly non-atomic and
  requires risk confirmation.
- Orphan deletion is listed and confirmed before modification; kept files are
  preserved; archive paths escaping the target root are rejected.
- 7z/RAR cannot be selectively extracted; reinstall extracts to sibling staging
  and swaps only after success.
- Share receive validates both the share-code info-hash and SHA-256 against
  fetched metadata before touching the target; staging is operation-private and
  removed on drop; symlinked or non-directory parents are rejected.
- Library modules use `thiserror`; the CLI binary uses `anyhow`.
- Optional features (history, filters, manifest, resume, deferred cleanup)
  stay off unless explicitly enabled. Torrent working files live under the
  cache `work-<pid>` directory and are removed when a run finishes unless the
  completion prompt keeps them and registers them for deferred cleanup.
- P2P requires reachable peers (direct, VPN, or port forward); GameUP does not
  promise automatic NAT traversal.

## Persistence and data locations

Configuration directory: `$XDG_CONFIG_HOME/gameup`, else `~/.config/gameup`,
else `<temp>/gameup`.

- `settings.json`: `completion_prompt`, `download_limit_kib`,
  `upload_limit_kib`, `max_connections`, `listen_port` (0 means unlimited/default
  or a free port). Read as defaults by CLI/TUI/GUI; per-run flags/fields
  override them.
- `profiles.json`: named `Profile` records with target, source descriptor,
  prefix, and options.

Cache directory: `$XDG_CACHE_HOME/gameup`, else `~/.cache/gameup`, else
`<temp>/gameup`.

- `work-<pid>`: per-run torrent/sharing work area (or `<DIR>/work-<pid>` with
  `--work-dir DIR`), normally deleted on exit.
- `deferred-cleanup.json`: paths kept for later `cleanup`/UI Cleanup.
- `resume/<40-hex v1 info-hash>/` plus `resume/<hash>.state.json`: opt-in
  interrupted-torrent data, discarded on success or `--discard-resume`.
- `history/<sha1 of canonical target path>/state.json` and `files/<relative>`:
  opt-in rollback history entries.

The optional target manifest lives at `<target>/.gameup-manifest`. See
[maintenance.md](maintenance.md) for user-facing cleanup and troubleshooting.

## Extension points

- **CLI command or option:** add the clap definition in `src/cli/args.rs` and
  the handler in the matching `src/cli/` module (sharing output helpers from
  `src/cli/output.rs` and common target/runtime helpers); add shared behavior
  in the library rather than in the binary. Update both READMEs and the
  relevant docs and tests.
- **TUI or GUI control:** add state/transition in the matching `src/tui/model/`
  or `src/gui/state/` submodule and render it in the matching `view/` module;
  keep I/O and worker execution in `app/` and shared option mapping in
  `flow.rs`. Add
  headless tests in `tests/tui_model.rs`/`tests/tui_view.rs` or
  `tests/gui_state.rs`/`tests/gui_view.rs`.
- **New source type or pipeline stage:** extend `flow` request/outcome types so
  both front-ends share behavior; keep networking out of ZIP parsing, diffing,
  and extraction; keep lazy piece selection inside `src/torrent/`.
- **ZIP feature:** implement parsing in `src/ziparch/parser.rs` and
  extraction in `src/ziparch/extract.rs`, and test it without live peers in
  `tests/integration.rs` or unit tests; keep entry path safety checks.
- **Share code format change:** bump `SHARE_VERSION` in `src/share/mod.rs`, keep
  old codes rejected explicitly, and update share tests and docs.
- **Front-end addition:** call the library core directly, reuse `flow`,
  `progress`, `worker`, and `picker`, and never shell out to another front-end.
- **Documentation:** keep [docs/README.md](README.md) and the source list above
  synchronized with the repository; `tests/docs.rs` enforces link resolution,
  the complete `src/**/*.rs` list, and README/AGENTS/CONTRIBUTING references.
