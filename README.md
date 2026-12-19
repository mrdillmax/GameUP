# GameUP

Rust tool for updating or installing any local folder from an archive or a
BitTorrent swarm, downloading only the pieces that cover new or modified
files. Running `gameup` without a subcommand starts an interactive terminal
UI; the CLI subcommands below cover the same operations.

## How it works

- **ZIP archives** are updated selectively:
  1. Only the archive tail (End of Central Directory + ZIP64 records) and the
     Central Directory are parsed, fetching just the torrent pieces that hold
     them.
  2. The archive entries are diffed against the installed folder by size and
     CRC32; orphan deletion is optional.
  3. Only entries whose compressed spans overlap changed files are requested
     from the swarm, streamed to a temporary sibling file, CRC32-verified and
     atomically renamed into place.
- **7z and RAR archives** fall back to a clean full reinstall: the archive is
  listed with the external `7z` executable, changes are shown, the archive is
  extracted to a sibling staging folder, and only then is the old target folder
  replaced. On extraction failure the old install is untouched.
- RAR support delegates extraction to the system `7z` process (7-Zip); GameUP
  does not link or bundle UnRAR code, so there are no UnRAR licensing issues.
- Plans and progress are UI-agnostic events (`UpdateEvent`) so a TUI/GUI can be
  added later.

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

# Apply a selective ZIP update or a clean 7z/RAR reinstall
gameup update --archive app.zip --target-dir "/path/to/App" --confirm-delete
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App"
gameup update --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App" --force-reinstall

# Install into a new or empty directory (--force cleanly replaces a non-empty one)
gameup install --archive app.zip --target-dir "/path/to/App"
gameup install --torrent app.zip.torrent --peer 127.0.0.1:6881 --target-dir "/path/to/App"

# Share an archive over BitTorrent
gameup create-torrent game.zip
gameup seed game.zip --port 6881
```

`plan` prints archive size and piece count, changed compressed vs uncompressed
totals, free/total disk space on the target filesystem, and whether the plan
fits. `update` additionally reports actual transfer/payload stats for torrents
and how much was saved versus downloading the full archive.

## Build requirements

- `g++` (C++17) and `pkg-config` with `libtorrent-rasterbar`
- Boost headers, found via `BOOST_ROOT`, `/usr/include`, `/usr/local/include`,
  or `~/.local/boost/include`
- `7z` for 7z/RAR listing and extraction (`GAMEUP_7Z` overrides the executable)

Run `cargo test` for unit and integration tests. Integration tests use local
loopback seeding and require no external network; the 7z/RAR reinstall tests
skip green when `7z` or `rar` is absent.
