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
(source of truth: `HELP_LINES` in `src/tui/model.rs`). The manual checks
below only need `Enter`, `Tab`, `Down`, `y`, and typing paths.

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
