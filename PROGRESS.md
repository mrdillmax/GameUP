# GameUP PROGRESS

Updated: 2026-12-15

## Done

- [x] Baseline CLI implementation (Steps 1–4): ZIP tail/Central Directory parser
  with ZIP64 and `store`/`deflate`/`zstd` extraction, CRC32+size diff engine,
  pure byte-ranges-to-pieces mapper, lazy piece-selecting `TorrentReader` over
  libtorrent, atomic verified extraction, loopback seeder.
- [x] 7z/RAR clean full-reinstall fallback via external `7z` (no UnRAR library
  linked/bundled), staging directory swap, prefix filtering, change listing.
- [x] `install` command with `--force` non-empty-directory protection.
- [x] Disk-space display in plans (currently sums changed uncompressed bytes;
  needs correction under T1), archive/change sizes, torrent savings reporting.
- [x] Torrent `--force-reinstall`, filename-based ZIP detection avoiding extra
  piece 0 fetch, no look-ahead piece selection, `thiserror` in `lt.rs`.
- [x] Integration tests: 16 unit + 5 integration green, including real RAR
  fixture with system `rar` 7.30; release binary builds.
- [x] Real-data verification: `plan` on
  `/home/dill/Завантажене/Crime-Simulator-AnkerGames.zip` vs
  `/mnt/HDD500GB/Crime Simulator` (`--prefix "Crime Simulator/"`) reported 31
  modified, 260 unchanged, 0 new, 313 archive entries; read-only.
- [x] Git commits `161b9c0`, `d6c8637`, `1e433c7` on `master` (not pushed).
- [x] New-phase docs authored with `writing-for-agents`: `SPEC.md`, `PLAN.md`,
  `PROGRESS.md`, and `AGENTS.md` pointers/workflow rules.

## Agreed decisions

- [x] C4 deletion policy (2026-12-15): default warns and shows the exact list of
  local files absent from the new archive, then deletes all of them after
  confirmation; the user can choose which listed files to keep; the manifest is
  an optional additional mode, not the default mechanism.

## In progress

- [ ] P0.1 Requirements clarification for new phase. C4 deletion-tracking topic
  resolved and recorded in `SPEC.md`/`PLAN.md`; no implementation code for new
  tasks has been started.

## Next

1. Ask next topic: C5 disk-space accounting (net permanent change vs temporary
   peak, and how the plan/update should display and guard it).
2. Continue remaining topics one at a time: P2P sharing transport/UX (C8),
   TUI/GUI approach (C6/C7), `PEC.md` naming.
3. Finalize `SPEC.md` and `PLAN.md`; mark P0.1 complete.
4. Start independent tasks only after their decisions are agreed; tests first.

## Blocked / Open questions

- C5: exact net-change vs temporary-peak disk accounting requirements.
- C8: P2P transport and share link/address UX.
- C6/C7: TUI/GUI technology and packaging choices.
- Naming: confirm whether `PEC.md` is intended separately or means `SPEC.md`.
