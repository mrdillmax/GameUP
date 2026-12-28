# GameUP

**English** | [Українська](README.uk.md)

![GameUP banner: update a folder from an archive or a peer, transferring only changed pieces](docs/images/banner.png)

GameUP installs and updates a folder on your computer from a local archive or from another person over BitTorrent. For ZIP archives it transfers and writes only the files that changed. You can use it for game folders, applications, mods, or any other set of files.

- **Smaller updates.** ZIP updates fetch only the torrent pieces that cover changed entries and write only changed files. You keep the rest of the folder as it is.
- **Checks before writing.** The plan lists new and modified files, local files that would be deleted, net permanent disk change, temporary peak space, and free space. GameUP stops if free space is below the peak.
- **Safer replacements.** GameUP writes changed files to a temporary sibling file, verifies size and CRC32, syncs, and renames it into place. A failed write leaves the old file untouched. 7z and RAR archives unpack into a staging folder before the swap.
- **Direct folder sharing.** Share a folder as one multi-file torrent without creating a temporary archive. The receiver gets a one-line share code, verifies its SHA-256 fingerprint, downloads only differing pieces, and writes only changed files.
- **Terminal and desktop.** `gameup` opens the terminal UI. `gameup-gui` opens the native desktop app. Both include a built-in file and folder browser and use the same update core.

## Screenshots

TUI plan screen, with disk impact and the deletion keep-list:

![GameUP terminal UI showing a plan with changed files, disk impact, and a file offered for deletion](docs/images/tui.png)

Desktop GUI plan screen for the same update:

![GameUP desktop GUI showing the plan page, SHA-256 fingerprint, disk impact tiles, changed files, and deletion list](docs/images/gui.png)

## Download and install

Prebuilt releases target Linux x86_64 and Windows x86_64. Open the [latest GitHub release](https://github.com/mrdillmax/GameUP/releases/latest), download the artifact for your system, and verify it against `SHA256SUMS`.

Linux offers several formats. All include both `gameup` (terminal UI) and `gameup-gui` (desktop GUI); the installable packages also add a desktop entry, the GameUP icon, and the README files.

- **Portable archive (`.tar.gz` or `.tar.xz`).** Unpack it and run one of the binaries inside:

  ```sh
  tar -xf gameup-VERSION-linux-x86_64.tar.gz
  ./gameup-VERSION-linux-x86_64/gameup        # terminal UI
  ./gameup-VERSION-linux-x86_64/gameup-gui    # desktop GUI
  ```

  For the `.tar.xz` archive use `tar -xf gameup-VERSION-linux-x86_64.tar.xz`. Add the unpacked folder to your `PATH` to run the programs by name.

- **Debian/Ubuntu (`.deb`).** Install with `apt` so missing dependencies are resolved automatically:

  ```sh
  sudo apt install ./gameup_VERSION_amd64.deb
  ```

  Alternatively use `sudo dpkg -i gameup_VERSION_amd64.deb`, then `sudo apt-get -f install` if dependencies are missing.

- **Fedora/RHEL/openSUSE (`.rpm`).** On Fedora and RHEL run:

  ```sh
  sudo dnf install ./gameup-VERSION-1.x86_64.rpm
  ```

  On openSUSE use `sudo zypper install ./gameup-VERSION-1.x86_64.rpm`; on systems without a package manager helper, `sudo rpm -i gameup-VERSION-1.x86_64.rpm`.

- **Arch Linux (`.pkg.tar.zst`).** The Arch package is built in an Arch Linux environment against Arch's own libraries:

  ```sh
  sudo pacman -U gameup-VERSION-1-x86_64.pkg.tar.zst
  ```

- **Arch Linux (AUR).** With an AUR helper, install the source package `gameup` (builds from the release tag) or the prebuilt package `gameup-bin` (downloads the release archive):

  ```sh
  yay -S gameup        # build from source
  yay -S gameup-bin    # prebuilt binaries
  ```

  Both provide `gameup`, install the same desktop entry and icons, and are updated automatically by the release workflow.

- **AppImage (CLI and GUI).** `gameup-VERSION-x86_64.AppImage` is the terminal UI and `gameup-gui-VERSION-x86_64.AppImage` is the desktop GUI. Both bundle the third-party shared libraries GameUP needs:

  ```sh
  chmod +x gameup-VERSION-x86_64.AppImage gameup-gui-VERSION-x86_64.AppImage
  ./gameup-VERSION-x86_64.AppImage
  ./gameup-gui-VERSION-x86_64.AppImage
  ```

  If AppImages do not start because FUSE is unavailable, install `libfuse2` (for example `sudo apt install libfuse2`) or run them with `--appimage-extract-and-run`.

Windows: download `gameup-VERSION-windows-x86_64-setup.exe` and run it to install GameUP for your user without administrator rights. The installer adds Start menu shortcuts for the desktop GUI (`gameup-gui.exe`) and terminal UI (`gameup.exe`), can optionally add a desktop shortcut and the install folder to `PATH`, and includes an uninstaller. To use a portable copy instead, download `gameup-VERSION-windows-x86_64.zip` and extract it; then run `gameup.exe` or `gameup-gui.exe` and add the extracted folder to `PATH` yourself. Both packages include the MinGW runtime DLLs and the libraries GameUP needs, so you do not need MSYS2. The installer is not code-signed, so Windows SmartScreen may show a warning; verify the SHA-256 hash before running it.

Verify the downloaded files against `SHA256SUMS`. It covers every published file: the Linux portable archives, `.deb`, `.rpm`, Arch package, both AppImages, and the Windows installer and zip.

```sh
sha256sum -c --ignore-missing SHA256SUMS
```

On Windows, compute a file's hash with `certutil -hashfile gameup-VERSION-windows-x86_64-setup.exe SHA256` (or use the `.zip` name for the portable archive) and compare it with `SHA256SUMS`.

To list or extract `.7z` and `.rar` archives, install 7-Zip and make sure `7z` is on your `PATH`. You can also pass `--seven-zip PATH` or set the `GAMEUP_7Z` environment variable to the executable. ZIP updates use the built-in parser and do not need 7-Zip. Multi-volume `.7z.001` and `.rar.001` sets work through 7-Zip; split ZIP volumes are not supported.

Other platforms can build from source. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Quick start with the terminal UI

Run `gameup` with no arguments. Use the arrow keys and `Enter`, or click with the mouse.

1. Choose **Update** to change an existing folder, or **Install** for a new or empty folder. **Verify** checks an installed folder and can repair missing or modified files.
2. On the source screen, pick **Archive**, **Torrent**, or **Share code** with `Tab`. Type a path or share code, or press `Ctrl+O` (or click **Browse**) to select a file or folder.
3. Enter the target folder. Accept the detected prefix or type your own, then continue to **Options**.
4. Review the options and press `Enter` to create the plan.
5. On the plan screen, check changed files, deletions, and disk impact. Press `Space` on a file under **Deletions** to keep it. Press `Enter` to start, then confirm.

The main menu also opens **Profiles**, **Share**, **Cleanup**, and **Help**. The **Help** screen lists every key and mouse action. For manual checks, see [docs/tui-checklist.md](docs/tui-checklist.md).

## Quick start with the desktop GUI

Run `gameup-gui`.

1. Choose **Update**, **Install**, **Verify**, **Profiles**, **Share**, or **Cleanup** in the left sidebar.
2. Pick the source type, enter a path or share code, or use **Browse source** and **Browse target**. Select **Next: Options**.
3. Set the options you need and click **Plan** (or **Verify target**).
4. Review the plan, disk impact, and deletion list. Click **Run update** (or **Run install**) and confirm the dialog.

The share pages show **Copy** buttons for the share code and fingerprint. For the full control reference, see [docs/gui-checklist.md](docs/gui-checklist.md).

## Common CLI tasks

The `gameup` command covers update, install, verify, profile, share, cleanup, history, and doctor actions. Run `gameup --help` or `gameup COMMAND --help` for the complete option list.

Preview changes without modifying the target:

```sh
gameup plan --archive app.zip --target-dir "/path/to/App"
```

Apply an update from a local archive. If the new archive no longer contains local files, `update` requires `--confirm-delete`. Add `--keep PATH` for each local file you want to preserve:

```sh
gameup update --archive app.zip --target-dir "/path/to/App" --confirm-delete
gameup update --archive app.zip --target-dir "/path/to/App" --confirm-delete --keep "saves/profile.dat"
```

Install into a new or empty directory. Add `--force` to replace a non-empty directory:

```sh
gameup install --archive app.zip --target-dir "/path/to/App"
```

Update from a torrent file or magnet URI. Add `--peer HOST:PORT` for a direct peer:

```sh
gameup plan --torrent app.zip.torrent --peer 192.168.1.20:6881 --target-dir "/path/to/App"
gameup update --torrent app.zip.torrent --peer 192.168.1.20:6881 --target-dir "/path/to/App" --confirm-delete
```

Verify an installed folder and repair only missing or modified files:

```sh
gameup verify --archive app.zip --target-dir "/path/to/App"
gameup verify --repair --archive app.zip --target-dir "/path/to/App"
```

Share a folder and receive it on another machine:

```sh
# Sender: print a one-line gameup://share/1/... code and seed until Ctrl+C
gameup share "/path/to/Folder" --peer-ip 10.147.20.10 --port 6881 --exclude "cache"

# Receiver: plan first, then apply and confirm deletions
gameup plan --share-code 'gameup://share/1/...' --target-dir "/path/to/Target"
gameup update --share-code 'gameup://share/1/...' --target-dir "/path/to/Target" --confirm-delete
```

Save, list, and run named profiles that remember the target, source, prefix, and options:

```sh
gameup profile save app --target-dir "/path/to/App" --archive app.zip --prefix "App/"
gameup profile list
gameup profile plan app
gameup profile update app
gameup profile verify app --repair
gameup profile remove app
```

Run environment checks for 7-Zip, permissions, disk space, network ports, and an optional archive:

```sh
gameup doctor
gameup doctor --archive app.zip --log gameup-doctor.log
```

To share a single archive file instead of a folder, create its torrent and seed it:

```sh
gameup create-torrent game.zip
gameup seed game.zip --port 6881
```

The receiver then uses `--torrent game.zip.torrent --peer SENDER_IP:6881`.

## Disk space and deletions

GameUP reports two disk numbers before an update:

- **Net change** is the permanent difference in used space after the update: new and changed bytes minus bytes freed by replaced or deleted files.
- **Temporary peak** is the largest extra space needed while the update runs, for the replaced files' temporary copies and torrent work data on the same filesystem.

GameUP blocks the run when free space is below the temporary peak. On a full disk you can choose low-space mode (`--low-space --confirm-low-space-risk`). It removes old files before writing new ones, needs roughly the net change, and is non-atomic: a crash or power loss can corrupt files being replaced. The TUI and GUI show a risk warning before enabling it.

When local files are missing from the new archive, GameUP shows the exact list before changing the folder. The default selection deletes those files. Keep individual files with `--keep PATH`, Space in the TUI plan, or the checkboxes in the GUI plan. `--manifest` records installed files in `.gameup-manifest`; it is optional.

Selective piece-level updates apply to ZIP archives. 7z and RAR archives use a clean full reinstall: GameUP lists the changes, extracts the archive into a sibling staging folder, then replaces the target. If extraction fails, the old folder stays in place.

## Optional features

These features stay off unless you enable them:

- **Rollback history.** Add `--history` (or enable **Keep rollback history** in the UI) to save replaced and deleted files before an update. Restore them with `gameup rollback --target-dir DIR`. Inspect or remove stored copies with `gameup history` and `gameup history --clear`.
- **Include and exclude filters.** Add repeatable `--include GLOB` and `--exclude GLOB` flags (or the filter fields in the UI) to restrict which archive entries are installed. Exclude wins over include. GameUP warns that a partial install can break the program. Share-code sources reject filters.
- **Resume for torrents.** Add `--resume` to keep partial torrent pieces after an interruption and continue on the next run. Add `--discard-resume` to delete saved resume data and start fresh. Successful runs remove it.
- **SHA-256 checks.** `gameup plan` displays the archive SHA-256 fingerprint. `plan`, `update`, `install`, and `verify` accept `--sha256 HEX` and stop before changing anything if the archive or share fingerprint differs.
- **Network limits.** Set download and upload limits, maximum connections, and listen port in the TUI or GUI options, or with `--download-limit`, `--upload-limit`, `--max-connections`, and `--listen-port`. Defaults live in `~/.config/gameup/settings.json` (`$XDG_CONFIG_HOME/gameup/settings.json` when set).

## Sharing over a VPN

GameUP peers must be able to reach each other directly or through a VPN or port forward. For a ZeroTier network, follow the [two-machine ZeroTier walkthrough](docs/zerotier-walkthrough.md) for addresses, firewall rules, share codes, and troubleshooting. The TUI and GUI share screens use port `6881` and the auto-detected local IPv4; on a VPN-only network, generate the code with `gameup share --peer-ip YOUR_VPN_IP` and paste that code into the receiver.

## Documentation

Start with the [documentation index](docs/README.md), which lists every user and maintainer guide.

- [Maintenance and troubleshooting](docs/maintenance.md): runtime dependencies, 7-Zip, `doctor` and logs, stored settings, profiles, resume data, rollback history, cleanup, and common fixes
- [TUI manual checklist](docs/tui-checklist.md)
- [GUI manual checklist](docs/gui-checklist.md)
- [ZeroTier sharing walkthrough](docs/zerotier-walkthrough.md)
- [Architecture overview](docs/architecture.md)
- [Development guide](docs/development.md)
- [Release and packaging guide](docs/release.md)
- [Contributing and building from source](CONTRIBUTING.md)
