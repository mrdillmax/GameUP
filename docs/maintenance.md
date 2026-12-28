# Maintenance and troubleshooting

This guide is for people using and maintaining GameUP installations: runtime
dependencies, the `doctor` command and logs, stored data, cleanup, and common
failure recovery. For installation and everyday usage see
[README.md](../README.md) and [README.uk.md](../README.uk.md); for contributor
procedures see [development.md](development.md) and [release.md](release.md).

## Runtime dependencies

- **Linux tarballs:** `gameup` and `gameup-gui` dynamically use system glibc
  (Ubuntu 22.04 baseline), libstdc++, libgcc, `libtorrent-rasterbar`, and
  OpenSSL; install the corresponding distribution libraries. GUI additionally
  needs X11/Wayland libraries for the desktop session.
- **`.deb`:** `apt install ./gameup_VERSION_amd64.deb` resolves declared
  dependencies (`libc6`, `libstdc++6`, `libgcc-s1`/`libgcc1`,
  `libtorrent-rasterbar2.0`/`libtorrent-rasterbar2.0t64`,
  `libssl3`/`libssl3t64`). The package installs both `gameup` and `gameup-gui`,
  the desktop entry, icons, and README files under `/usr/share/doc/gameup/`.
- **RPM:** install with `dnf`/`zypper` (or `rpm -i`); the package requires
  `libtorrent-rasterbar` and expects the distribution's C++/OpenSSL runtime.
  Arch package installs with `pacman -U` and depends on Arch's
  `libtorrent-rasterbar`, `boost-libs`, `gcc-libs`, and `glibc`. The AUR
  packages `gameup` (source build) and `gameup-bin` (prebuilt release archive)
  provide the same installed files and dependencies.
- **AppImages:** `gameup-VERSION-x86_64.AppImage` (terminal UI/CLI) and
  `gameup-gui-VERSION-x86_64.AppImage` (desktop GUI) bundle third-party shared
  libraries. They need FUSE (`libfuse2` on Debian/Ubuntu) or can run with
  `--appimage-extract-and-run` (for example
  `./gameup-VERSION-x86_64.AppImage --appimage-extract-and-run --help`).
- **Windows installer:** run `gameup-VERSION-windows-x86_64-setup.exe`. It
  installs per user without administrator rights under the local programs
  directory (default `%LOCALAPPDATA%\Programs\GameUP`), adds Start menu
  shortcuts for the GUI and terminal UI, optionally creates a desktop shortcut
  and adds the install folder to `PATH`, and registers an uninstaller
  (`unins000.exe`, also listed in Windows Settings > Apps). It bundles the same
  `gameup.exe`, `gameup-gui.exe`, `README.md`, and MinGW/libtorrent/Boost/OpenSSL
  DLLs from `/ucrt64/`; no MSYS2 installation is needed. The installer is not
  code-signed, so verify its SHA-256 against `SHA256SUMS` if SmartScreen warns.
- **Windows zip:** extract
  `gameup-VERSION-windows-x86_64.zip`; it contains the same binaries,
  `README.md`, and DLLs for a portable copy without installation. No MSYS2
  installation is needed to run it.
- **7-Zip:** required only for `.7z` and `.rar` listing/extraction (including
  `.7z.001`/`.rar.001` multi-volume sets). ZIP parsing and selective updates are
  built in. `gameup` looks for `--seven-zip PATH`, then the `GAMEUP_7Z`
  environment variable, then `7z` on `PATH` (the doctor checks `GAMEUP_7Z` and
  `7z`/`7zz`/`7za`). Install 7-Zip (`p7zip-full` on Debian/Ubuntu) or point to
  its executable. Split ZIP volumes are not supported by the 7-Zip reinstall
  path.

## Doctor and logs

Run environment diagnostics before or during troubleshooting:

```sh
gameup doctor
gameup doctor --archive /path/to/archive.zip --log gameup-doctor.log
```

`doctor` prints one `PASS`, `WARN`, or `FAIL` line per check:

- **7-Zip/RAR:** finds a working executable from `GAMEUP_7Z`, else `7z`, `7zz`,
  or `7za` on `PATH` (running `--help` to verify it); a missing tool is `WARN`
  because ZIP updates still work.
- **Permissions:** creates and removes a probe file in the current directory;
  `FAIL` means that directory is not writable (run from a writable directory or
  fix permissions).
- **Disk space:** queries free/total space for the current directory; reports
  `WARN` if the filesystem query fails and `FAIL` if zero bytes are available.
- **Network/port:** tries to bind `127.0.0.1` on `listen_port` from
  `settings.json` (`0` selects an ephemeral port). A conflict reports `FAIL`
  with the occupied port; choose another `--listen-port` or stop the conflicting
  process.
- **Archive readability** (optional with `--archive`): missing/not-a-file is
  `FAIL`, ZIP files are opened with the built-in parser (`FAIL` if corrupt or
  unreadable), and other files are checked for openability.

`--log FILE` writes a plain-text log with `Phase: doctor-start`, the same check
lines, and `Phase: checks-complete`. `doctor` prints failures but still exits
successfully; read the report lines. For normal runs use `--work-dir DIR` to
choose the temporary torrent work location, and `--resume` /
`--discard-resume` for partial torrent data.

## Stored data and cleanup

GameUP stores data in per-user configuration and cache directories:

- Config directory: `$XDG_CONFIG_HOME/gameup` if set, else `~/.config/gameup`,
  else the system temp directory plus `gameup`.
- Cache directory: `$XDG_CACHE_HOME/gameup` if set, else `~/.cache/gameup`, else
  the system temp directory plus `gameup`.

| Location | Created when | What it stores | How to remove or manage |
| --- | --- | --- | --- |
| `<config>/settings.json` | You create/edit it | Defaults: `completion_prompt` (bool), `download_limit_kib`, `upload_limit_kib`, `max_connections`, `listen_port` (`0` = unlimited/default or free port). Read by CLI/TUI/GUI; per-run flags/fields override. | Edit the JSON file or delete it to return to defaults. There is no automatic settings writer; keep valid JSON. |
| `<config>/profiles.json` | `gameup profile save` | Named profiles (target, source descriptor, prefix, options). | `gameup profile list`, `gameup profile remove NAME`, or delete the file. TUI/GUI profile lists also warn when recorded paths are missing. |
| `<cache>/work-<pid>` (or `<DIR>/work-<pid>`) | Torrent/share runs | Temporary torrent metadata/piece work files; removed when the run finishes normally. | Normally automatic. If `completion_prompt` is enabled and you choose **Keep for later**, the path is registered in `deferred-cleanup.json`; run `gameup cleanup` or use **Cleanup** in TUI/GUI. |
| `<cache>/deferred-cleanup.json` | Keeping work data, or deferred cleanup entries | Paths of kept temporary work directories. | `gameup cleanup` (lists and removes items and the registry) or TUI/GUI **Cleanup** (confirmation required). |
| `<cache>/resume/<40-hex v1 info-hash>/` and `resume/<hash>.state.json` | `--resume`/`--discard-resume` on torrent updates | Partial torrent archive and resume state. | Successful selective runs remove it; `--discard-resume` removes it before starting fresh. You can also delete the `resume` directory when no GameUP run is active. |
| `<cache>/history/<sha1 of canonical target path>/state.json` and `files/<relative>` | Opt-in `--history` or UI **Keep rollback history** | Previous replaced/deleted files (or full previous target tree for reinstall), plus added-file list for rollback. | `gameup history [--target-dir DIR]` shows size; `gameup history --clear [--target-dir DIR]` deletes copies; `gameup rollback --target-dir DIR` restores and removes the entry. |
| `<target>/.gameup-manifest` | Opt-in `--manifest` or UI manifest option | JSON list of GameUP-installed files (ownership tracking). | Keep it to track installed files; delete it only to reset ownership tracking. |

`gameup cleanup` removes all deferred items listed in the registry and prints
the freed bytes. It refuses nothing except filesystem errors; fix permissions
if removal fails. TUI/GUI cleanup screens list the same items and require
confirmation before removing them.

## Common problems and fixes

**A deletion warning blocks an update.** Local files absent from the new archive
are listed before changes. Pass `--confirm-delete` to allow deletion, or
preserve files with repeatable `--keep PATH` (or Space/checkbox keep selection
in the UIs). The default deletes all unkept orphans after writes succeed.

**Update says there is not enough free space.** Default atomic mode needs
temporary peak space (new bytes for replaced files plus same-filesystem torrent
work data). Free space, move `--work-dir` to another filesystem if available, or
use low-space mode:
`gameup update ... --low-space --confirm-low-space-risk` (or the UI low-space
option and risk confirmation). Low-space mode removes old files before writing
new ones, needs roughly net change, and is explicitly non-atomic: an interruption
or crash can corrupt or lose files being replaced. Keep rollback history enabled
if using it on important data.

**7z/RAR operations fail with "archive tool not found".** Install 7-Zip and
ensure `7z` is on `PATH`, or pass `--seven-zip /path/to/7z` (TUI/GUI use the
`GAMEUP_7Z` environment variable or `7z` on `PATH`). Check with `gameup doctor`.
Multi-volume sets missing a numbered volume fail with an explicit missing-volume
error; restore the missing file. Split ZIPs (`.z01`, `.zip.001`) are rejected by
the 7-Zip reinstall path and are not supported for selective updates; use a
complete ZIP.

**Torrent metadata times out or peers cannot connect.** Verify the peer address
and firewall port (`--port`, default `6881`; `--listen-port` for outgoing
sessions). Pass `--peer HOST:PORT` if the tracker/DHT cannot discover the peer,
check the sender is still seeding, and on a VPN use the sender's VPN IP in the
share code (`gameup share --peer-ip ...`) or `--peer`. Increase `--timeout`
(default 600 s). DHT and local peer discovery are off unless `--dht`/`--lsd`;
use them only when public discovery is intended. Confirm listen port
availability with `gameup doctor`.

**A share code fails or fingerprint mismatch is reported.** Copy the complete
`gameup://share/1/...` line from the sender. The receiver checks the code's
info-hash and SHA-256 against fetched metadata before touching the target; a
mismatch means the code is stale/tampered or the shared content changed. Stop
the sender, regenerate a fresh code on the same folder, and retry. Share-code
sources reject `--include`/`--exclude` filters. If choosing a VPN/LAN interface,
regenerate the code with `--peer-ip` (the TUI/GUI sender uses port `6881` and
the auto-detected local IPv4).

**Torrent resume data is stale or unexpected.** Saved partial data is announced
by `plan`/`update` when present. Use `--resume` to continue it, or
`--discard-resume` to delete it before starting fresh. You can also remove
`<cache>/resume` while no torrent run is active.

**History is using disk space.** Run `gameup history` to list entries and
stored bytes, `gameup history --target-dir DIR` for one target, and
`gameup history --clear` (optionally with `--target-dir`) to delete snapshots.
Rollback restores replaced/deleted files and removes files added by the update,
then frees the entry. Rollback validates paths and preserves permissions.

**A profile reports missing paths.** `gameup profile list` warns when a saved
source or target no longer exists; move the files back, update the profile by
re-saving it with `gameup profile save ...`, or remove it with
`gameup profile remove NAME`.

**A filter produced a partial install.** `--include`/`--exclude` (or UI filter
fields) intentionally skip unmatched entries and preserve local files they would
have replaced; the plan warns that partial installs can break the program.
Clear the filters and run `update` or `verify --repair` to restore missing
content from the archive. Share-code sources do not accept filters.

**An installed file is corrupted or missing.** Run `gameup verify` with the
source (`--archive`, `--torrent`, or `--share-code`) and target; it reports
missing, size, CRC, or shared-content mismatches. `gameup verify --repair`
re-downloads/restores only affected files using the normal selective or
fallback pipeline and leaves unrelated user files untouched. If a torrent piece
fails hash verification, discard saved resume data and retry; if a ZIP fails
parsing, check the archive's SHA-256 (`--sha256`) and re-download it.

**Permission or symlink errors on the target.** GameUP needs write permission
for the target folder and its parents. Share receive refuses paths that traverse
a symlink or non-directory parent. Fix ownership/permissions or choose a target
directory whose parent chain is real directories, then retry. Run `doctor` from
a writable directory to verify basic permissions.

**The GUI does not start on Linux.** Install the X11/Wayland runtime libraries
for your desktop; for AppImages install `libfuse2` or run with
`--appimage-extract-and-run`. The Windows installer and zip already include
their DLLs; if a DLL is missing, reinstall with the installer or re-extract the
complete zip rather than copying only the `.exe`.

**Clean-up is needed after manual testing or a failed run.** Check the cache
directory for leftover `work-*` directories (they are normally removed or
registered), run `gameup cleanup` for deferred entries, and inspect
`gameup history` and `<cache>/resume`. Deleting an active run's work or resume
data can lose progress. Configuration and profile files are plain JSON and can
be removed independently to reset defaults and saved profiles.

## Escalation checklist

Before reporting a bug, collect: GameUP version (`gameup --version`), platform
and package type, exact command/UI steps, `gameup doctor --log doctor.log`
output, the error message, whether 7-Zip is installed, and relevant
settings/profile/history/resume context (avoid sharing share codes or private
paths publicly). Include whether the source was a local archive, torrent, or
share code and whether optional flags (`--resume`, `--history`, filters,
`--low-space`, `--manifest`) were enabled.
