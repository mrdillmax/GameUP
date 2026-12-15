# GameUP

Rust CLI for updating (or installing) a local game folder from an archive in a
BitTorrent swarm, downloading only the pieces that cover new or modified files.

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
  extracted to a sibling staging folder, and only then is the old game folder
  replaced. On extraction failure the old install is untouched.
- RAR support delegates extraction to the system `7z` process (7-Zip); GameUP
  does not link or bundle UnRAR code, so there are no UnRAR licensing issues.
- Plans and progress are UI-agnostic events (`UpdateEvent`) so a TUI/GUI can be
  added later.

## Commands

```sh
# Show planned changes and disk space requirements (no modifications)
gameup plan --archive game.zip --game-dir "/path/to/Game" --prefix "Game/"
gameup plan --torrent game.zip.torrent --peer 127.0.0.1:6881 --game-dir "/path/to/Game"

# Apply a selective ZIP update or a clean 7z/RAR reinstall
gameup update --archive game.zip --game-dir "/path/to/Game" --prefix "Game/" --confirm-delete
gameup update --torrent game.zip.torrent --peer 127.0.0.1:6881 --game-dir "/path/to/Game"
gameup update --torrent game.zip.torrent --peer 127.0.0.1:6881 --game-dir "/path/to/Game" --force-reinstall

# Install a game into a new or empty directory (--force cleanly replaces a non-empty one)
gameup install --archive game.zip --game-dir "/path/to/Game" --prefix "Game/"
gameup install --torrent game.zip.torrent --peer 127.0.0.1:6881 --game-dir "/path/to/Game"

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
