# TUI manual checklist

This checklist is for anyone verifying the GameUP interactive terminal UI by
hand. Running `gameup` without a subcommand starts the TUI; update, install,
folder sharing, and cleanup are all reachable from the main menu without
memorizing CLI flags. Planning is a step inside the Update and Install flows,
not a menu item. For sharing between two machines over a VPN, see
[zerotier-walkthrough.md](zerotier-walkthrough.md). The automated equivalents live in
`tests/tui_model.rs`, `tests/tui_view.rs`, and `tests/tui_pty.rs`.

## Keys, mouse, and confirmations

The in-app **Help** screen (main menu → **Help**) is the single authoritative
list of keys, mouse controls, button-to-key equivalents, and confirmations
(source of truth: `HELP_LINES` in `src/tui/model/mod.rs`). The manual checks below
only need `Enter`, `Tab`, `Down`, `y`, and typing paths.

For archive or torrent sources, targets, and share-folder paths, press `Ctrl+O`
or click **Browse**. Type to filter, move with `Up`/`Down`, and press `Enter` to
open a folder or choose a file. In folder mode, press `Ctrl+S` to choose the
current directory; press `Esc` to cancel.

## Check against a local archive

1. Create a small fixture archive:

   ```sh
   mkdir -p FIXTURE_DIR && cd FIXTURE_DIR
   echo alpha > a.txt && echo beta > b.txt
   zip -q -r ../GAME.ZIP a.txt b.txt
   ```

2. Run `gameup` and press `Enter` on **Update**.
3. Type the path to `GAME.ZIP` and press `Enter`.
4. Type a new target directory path and press `Enter`.
5. Skip the optional prefix with `Enter` (or type one and continue).
6. On the options screen, review the checkboxes and press `Enter` to start.
7. On the plan screen, check that the counts match the fixture (2 new files),
   then press `Enter` to run.
8. Confirm the result screen reports both files written, press `Enter`, and
   verify the files exist in the target directory.

## Check include/exclude filters (opt-in)

1. Reuse the `GAME.ZIP` fixture (or add a `.bin` file) and run the **Update**
   flow against a target directory.
2. On the options screen, move down past **Low-space mode** to the **Include
   filters** and **Exclude filters** rows. Type `**/*.txt` in Include and a
   matching pattern in Exclude (space-separated globs; leave both empty for a
   default unfiltered run). Confirm the partial-install warning appears under
   the rows.
3. Press `Enter` to plan. The plan screen shows the effective filter and the
   partial-install warning; only matching entries are listed as changes, and
   existing local files for filtered-out archive entries are not deletion
   targets.
4. Run the update and verify only included files were written while excluded
   local files remained untouched. Invalid patterns such as `/absolute` or
   `../up` are rejected before planning.
5. Check that switching to **Share code** hides the filter rows and clears any
   entered filters (share codes have no archive entries to filter).

## Check against a loopback torrent

1. In one terminal, seed the fixture archive:

   ```sh
   gameup seed GAME.ZIP
   ```

   This creates `GAME.ZIP.torrent` next to the archive and seeds it on port
   `6881`. Use `-p PORT` to pick another port.

2. In a second terminal, run `gameup`, choose **Update**, press `Tab` to
   switch to Torrent mode, and type the path to `GAME.ZIP.torrent` (or paste
   a magnet URI).

3. Continue to the target directory and prefix as above.

4. On the options screen, move down to the **Peers** row (above the Download
   limit, Upload limit, Max connections, and Listen port rows) and type
   `127.0.0.1:6881`. Leave the network rows at their settings defaults (or
   enter custom limits/port) and press `Enter` to start.

5. Confirm the working screen shows the torrent metadata line and piece
   progress, and that the run ends with the same result as the local-archive
   check.

## Check cleanup

After keeping a torrent run's work data (the post-run prompt, enabled with
`completion_prompt` in `~/.config/gameup/settings.json`), open **Cleanup**
from the main menu: the deferred items are listed, and `Enter` plus a `y`
confirmation removes them.

## Check folder sharing and receiving a share code

1. Create a small folder to share:

   ```sh
   mkdir -p SHARE_DIR/sub && echo alpha > SHARE_DIR/a.txt \
     && echo skip > SHARE_DIR/skip.txt && echo beta > SHARE_DIR/sub/b.txt
   ```

2. In one terminal seed it from the CLI with a loopback address:

   ```sh
   gameup share SHARE_DIR --exclude skip.txt --peer-ip 127.0.0.1 --port 6882
   ```

   Copy the printed `Share code:` line. Keep this terminal running.

3. In a second terminal run `gameup`, choose **Share** from the menu, type the
   path to `SHARE_DIR`, and press `Enter` to list files. Check that everything
   is selected by default, uncheck an entry with `Space` (mouse click works
   too), and press `Enter` to start sharing. Verify the **Share status** screen
   shows the share name, code, info-hash, peer address, SHA-256 fingerprint,
   content summary, and live seeding status. Press `c` to copy the code and
   `Esc` to stop sharing.

4. Back on the main menu choose **Update**, press `Tab` twice to select
   **Share code**, paste the code from step 2, enter a new target directory,
   skip the prefix, and review the options (DHT, LSD, extra peer addresses, and
   network limits/listen port are available for share-code sources). Press
   `Enter` to plan: the plan
   lists 2 new files, no `skip.txt`, piece savings, and disk impact.

5. Press `Enter` to run, confirm the result screen, and verify the target has
   `a.txt` and `sub/b.txt` but no `skip.txt`. Exit the sender with `Ctrl+C`.

## Check verification and repair

1. Install or update a target from a small archive as above.
2. Modify one file in the target, delete another, and add an unrelated user
   file that is not in the archive.
3. Run `gameup`, choose **Verify**, enter the archive path, target directory,
   skip the prefix with `Enter`, and press `Enter` on the Options screen (for
   torrent/share-code sources this is where peers, DHT, LSD, and network
   limits/listen port are set). The
   **Verify result** screen lists exactly the modified and missing files (no
   entry for the extra user file).
4. Press `Enter` or `r` (or click **Repair**). After repair the screen reports
   that the target is clean; confirm the two archive files are restored and the
   extra user file is still present.
5. Run **Verify** again and confirm it reports `OK` with no problems; `Enter`
   or `Esc` returns to the main menu.

## Check saved profiles

1. Save a profile from the CLI:

   ```sh
   gameup profile save demo --target-dir "/path/to/Target" --archive app.zip --prefix "App/" --manifest
   ```

2. Run `gameup`, move to **Profiles** on the main menu, and press `Enter`.
   The profile list shows `demo`, its source, and its target. Check that an
   empty list says no profiles are saved and `Esc` returns to the menu.
3. Select a profile with `Up`/`Down` and press `Enter` to load it for an
   update. The options screen reflects the saved source, target, prefix,
   manifest, and transfer options. Press `Enter` to plan and then run; verify
   the target receives the archive files.
4. Reopen **Profiles** and press `v` on a profile to verify its target through
   the same flow; `Esc` backs out without modifying anything. A profile whose
   source or target path disappeared reports a readable missing-path error.
5. Remove the profile with `gameup profile remove demo` and confirm it is gone
   from `gameup profile list`.
