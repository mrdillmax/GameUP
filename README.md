# GameUP

Rust tool for updating or installing any local folder from an archive or a
BitTorrent swarm, downloading only the pieces that cover new or modified
files. Running `gameup` without a subcommand starts an interactive terminal
UI; the CLI subcommands below cover the same operations. The TUI and GUI include
an in-app browser for archives, torrent files, target directories, and share
folders. You can also enter paths manually.

## How it works

- **ZIP archives** are updated selectively:
  1. Only the archive tail (End of Central Directory + ZIP64 records) and the
     Central Directory are parsed, fetching just the torrent pieces that hold
     them.
  2. The archive entries are diffed against the installed folder by size and
     CRC32; files absent from the new archive trigger a deletion warning and
     exact list where you can choose which files to keep (optional manifest
     mode is available too).
  3. Only entries whose compressed spans overlap changed files are requested
     from the swarm, streamed to a temporary sibling file, CRC32-verified and
     atomically renamed into place.
- **7z and RAR archives** fall back to a clean full reinstall: the archive is
  listed with the external `7z` executable, changes are shown, the archive is
  extracted to a sibling staging folder, and only then is the old target folder
  replaced. On extraction failure the old install is untouched.
- RAR support delegates extraction to the system `7z` process (7-Zip); GameUP
  does not link or bundle UnRAR code, so there are no UnRAR licensing issues.
  Numbered 7z/RAR volume sets are validated before listing or extraction, and
  missing volumes produce an explicit error. Split ZIP volumes are not supported
  by the clean-reinstall path; use a complete ZIP archive.
- **Folder sharing between people** builds one multi-file torrent directly from
  the selected files (no temporary archive), prints a single copyable share
  code, and lets the receiver compare local piece hashes, download only
  differing pieces, write changed files atomically, and apply the deletion
  warning/keep-selection flow. Plans and progress are UI-agnostic events shared
  by the TUI and GUI.
- **Transfer limits and network settings**: `download_limit_kib`,
  `upload_limit_kib`, `max_connections`, and `listen_port` in
  `~/.config/gameup/settings.json` (environment `XDG_CONFIG_HOME` places it
  under `gameup/settings.json`) provide defaults for torrent and share
  sessions, including loopback/LAN peers. The CLI flags `--download-limit`,
  `--upload-limit`, `--max-connections`, and `--listen-port` override them for
  one run, and the TUI/GUI options screens expose the same fields.
- **Profiles/library**: save named entries (target directory, local archive,
  torrent/magnet, or share code, optional prefix, and update options) in
  `~/.config/gameup/profiles.json`, list them with warnings when their source
  or target paths disappear, remove them, and launch plan/update/verify from a
  saved profile in the CLI, TUI, or GUI. Profiles are only written when saved.
- **Resume interrupted torrent updates** is opt-in: `update`/`install` with
  `--resume` keeps partial piece data in a stable per-info-hash cache
  directory, the next `--resume` run continues from the pieces already saved,
  and `--discard-resume` removes that saved data before starting fresh. Runs
  without these flags leave no persistent cache; a later run reports any saved
  resume data and its size so the user can choose `--resume` or
  `--discard-resume`. Successful completion removes the resume artifacts.
- **Optional include/exclude filters** are opt-in and off by default. Repeatable
  `--include GLOB` / `--exclude GLOB` flags (or the TUI/GUI options fields and
  saved profiles) restrict which archive entries are installed or updated;
  patterns match installed relative paths after prefix stripping, `**` crosses
  folders, and exclude wins over include. Use `dir/**` to exclude a directory's
  contents (`dir` matches only that path). Plans show the effective filter and
  warn that a partial install can break the program. Filtered-out entries count
  as expected files for deletion safety, so existing local copies are kept and
  never become orphan deletions; a clean reinstall preserves excluded local
  files across the staging swap. Filters are rejected for share-code sources.
- **Rollback history** is opt-in (`--history` on CLI plan/update/install/verify,
  the TUI/GUI options screens, or saved profiles): before modifying the target,
  GameUP backs up replaced/deleted files, the manifest when enabled, or the
  whole previous tree for a clean reinstall under
  `~/.cache/gameup/history/`. Plans expose the projected history bytes and the
  disk budget includes them when history shares the target filesystem.
  `gameup history` shows stored usage and `gameup history --clear` removes it;
  `gameup rollback --target-dir DIR` restores the saved previous version
  atomically, preserving file permissions and removing files added by the
  update. Without `--history` no history is created, and future update runs
  without it leave any existing saved history untouched for explicit cleanup.
- **SHA-256 fingerprint verification**: `plan`, `update`, `install`, and
  `verify` compute and display the archive SHA-256 fingerprint, and `--sha256
  <HEX>` verifies the expected hash before planning, extracting, or modifying
  the target (share codes carry and verify the info-dictionary SHA-256).

## Commands

The interactive terminal UI is documented in
[docs/tui-checklist.md](docs/tui-checklist.md) (keys, mouse controls,
confirmations, and a manual verification checklist). The native desktop GUI
is the separate `gameup-gui` binary (`cargo run --bin gameup-gui`); its
controls and manual verification checklist are in
[docs/gui-checklist.md](docs/gui-checklist.md). The CLI subcommands:

```sh
# Show planned changes and disk space requirements (no modifications)
gameup plan --archive app.zip --target-dir "/path/to/App"
gameup plan --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App"
# Verify an expected archive SHA-256 before planning or modifying the target
gameup plan --archive app.zip --sha256 <HEX> --target-dir "/path/to/App"

# Apply a selective ZIP update or a clean 7z/RAR reinstall
gameup update --archive app.zip --target-dir "/path/to/App" --confirm-delete
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App"
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App" --force-reinstall
# Throttle a torrent transfer for this run (limits are KiB/s; 0 = unlimited)
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --download-limit 512 --upload-limit 128 --target-dir "/path/to/App"
# Opt-in resume for interrupted torrent updates (discard starts fresh)
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --resume --target-dir "/path/to/App"
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --discard-resume --target-dir "/path/to/App"

# Opt-in partial install/update: only matching archive entries are written
gameup update --archive app.zip --target-dir "/path/to/App" \
  --include "**/*.txt" --exclude "**/debug/**"

# Install into a new or empty directory (--force cleanly replaces a non-empty one)
gameup install --archive app.zip --target-dir "/path/to/App"
gameup install --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App"

# Diagnose the environment (7-Zip/RAR, permissions, disk, network/port, optional archive)
gameup doctor
gameup doctor --archive app.zip --log /path/to/gameup-doctor.log

# Verify an installed directory and repair only affected files
gameup verify --archive app.zip --target-dir "/path/to/App"
gameup verify --repair --archive app.zip --target-dir "/path/to/App"
# Also works with --torrent/--peer, --share-code, and --prefix

# Opt-in rollback history: update with --history, inspect usage, roll back, clear
gameup update --archive app.zip --target-dir "/path/to/App" --confirm-delete --history
gameup history --target-dir "/path/to/App"
gameup rollback --target-dir "/path/to/App"
gameup history --target-dir "/path/to/App" --clear

# Share a folder directly and print a one-line `gameup://share/1/...` code
gameup share "/path/to/Folder" --exclude "cache" --peer-ip 192.168.1.10 --port 6881

# Receive a folder share code (plan first; confirm deletions explicitly)
gameup plan --share-code 'gameup://share/1/...' --target-dir "/path/to/Target"
gameup update --share-code 'gameup://share/1/...' --target-dir "/path/to/Target" --confirm-delete

# Save, list, and run named profiles (target, source, prefix, options)
gameup profile save app --target-dir "/path/to/App" --archive app.zip --prefix "App/" --manifest
gameup profile list
gameup profile plan app
gameup profile update app
gameup profile verify app --repair
gameup profile remove app

# Share an archive over BitTorrent
gameup create-torrent game.zip
gameup seed game.zip --port 6881
```

`plan` prints archive size and piece count, changed compressed vs uncompressed
totals, free/total disk space on the target filesystem, and whether the plan
fits. `update` additionally reports actual transfer/payload stats for torrents
and how much was saved versus downloading the full archive. The share code is
a single `gameup://share/1/<base64url>` line carrying the share name, v1
info-hash, sender `IP:port`, and the SHA-256 fingerprint of the bencoded info
dictionary; the receiver verifies the fingerprint before touching the target.
See [docs/zerotier-walkthrough.md](docs/zerotier-walkthrough.md) for a
two-machine ZeroTier walkthrough with firewall and address instructions.

## Build requirements

- `g++` (C++17) and `pkg-config` with `libtorrent-rasterbar`
- Boost headers, found via `BOOST_ROOT`, `/usr/include`, `/usr/local/include`,
  or `~/.local/boost/include`
- `7z` for 7z/RAR listing and extraction (`GAMEUP_7Z` overrides the executable)

Run `cargo test` for unit and integration tests. Integration tests use local
loopback seeding and require no external network; the 7z/RAR reinstall tests
skip green when `7z` or `rar` is absent.
