# GUI manual checklist

This checklist is for anyone verifying the GameUP desktop GUI by hand. The
GUI ships as the separate `gameup-gui` binary; the bare `gameup` command stays
the TUI. Build and run it with:

```sh
cargo run --bin gameup-gui
```

The GUI has no in-app help screen by design (SPEC C7): this document is the
procedure reference for controls and confirmations. The automated equivalents
live in `tests/gui_state.rs`, `tests/gui_app.rs` (headless state/glue, including
a loopback torrent plan+run), and `tests/gui_view.rs` (the real egui view
driven headlessly with keyboard and mouse events). For two-machine VPN sharing
see [zerotier-walkthrough.md](zerotier-walkthrough.md).

## Mouse and keyboard controls

- **Mouse:** click menu rows, source-type tabs, checkboxes, plan deletion rows,
  buttons, and modal buttons; scroll lists with the mouse wheel.
- **Scrollable lists and logs:** `Tab` focuses a list or log (a focus outline
  appears); `ArrowUp`/`ArrowDown` step, `PageUp`/`PageDown` page, and `Home`/
  `End` jump to the start or end. The same keys also scroll the list under the
  pointer. This covers the working log, plan changes and deletion lists, and
  cleanup items.
- **Main menu:** `Up`/`Down` move the selection (wrapping at both ends);
  `Enter` or `Space` activates it. A focused row also activates with
  `Enter`/`Space`.
- **Forms and pages:** `Tab` / `Shift+Tab` move focus through every widget in
  order (tabs, text fields, checkboxes, buttons). Type into a focused text
  field, or click it first. `Space` or `Enter` activates the focused button or
  toggles the focused checkbox.
- **Path picker:** choose **Browse source**, **Browse target**, or **Browse
  folder**. Type in **Filter**, move through matches with `Up`/`Down`, and press
  `Enter` to open a folder or select a file. Click **Choose** to use the file,
  or click **Choose this folder** to use the current directory. You can also
  press `Tab` to focus either button and `Space` to activate it. Press `Esc` or
  click **Cancel** to close the picker; manual path entry remains available.
- **Back:** `Esc` goes back from Setup, Options, Plan, Error, Cleanup, and the
  Share folder pages to the previous screen, the same as the **Back** button.
  On Share status, `Esc` or **Stop sharing** stops seeding and returns to the
  main menu. On the Verify result page, `Enter`/`Space` repairs when problems
  exist, `Esc`/**Back** returns to the menu.
- **Share pages:** choose **Share** in the main menu, type the folder and use
  **List files**; on the exclusion tree every entry is checked by default and
  clicking a checkbox (or `Tab`+`Space`) unchecks it to exclude that file or
  folder subtree. **Start sharing** opens the status page with **Copy**
  buttons for the one-line share code, name, info-hash, peer address, and
  SHA-256 fingerprint, plus live seeding status.
- **Confirmation dialogs:** the confirm button has keyboard focus when the
  dialog opens; `Enter` accepts it, `Tab` moves to **Cancel**, and `Esc` or a
  click on the backdrop cancels. Clicking a button works as expected.
- **Result:** `Enter`/`Space` (or the **OK** button) dismisses the result.
- **Completion prompt:** **Clean now** and **Keep for later** are reachable by
  click or `Tab`+`Enter`; `Enter`/`Space` with no focused widget and `Esc`
  choose the safe **Keep for later**.
- **Working:** progress and log are read-only; `Esc` is ignored while a plan or
  run is in progress.

Confirmation dialogs appear for low-space mode (non-atomic risk), installing
into a non-empty target, deleting local files absent from the archive, and
removing deferred cleanup data. The low-space warning text is also shown under
its checkbox once enabled.

## Check against a local archive

1. Create a small fixture archive:

   ```sh
   mkdir -p FIXTURE_DIR && cd FIXTURE_DIR
   echo alpha > a.txt && echo beta > b.txt
   zip -q -r ../GAME.ZIP a.txt b.txt
   ```

2. Run `gameup-gui` and choose **Update** (click it, or `Down`/`Up` + `Enter`).
3. Enter the path to `GAME.ZIP` and a new target directory path. Click each
   field or `Tab` to it and type; `Tab` to **Next: Options** and press
   `Enter`/`Space` (or click it).
4. On the options page, toggle checkboxes with the mouse or `Tab`+`Space`.
   Toggle **Low-space mode (non-atomic)**: the risk dialog must appear; cancel
   with `Esc` (the checkbox stays off), then enable it and confirm with
   `Enter`. Turn it off again for the normal run.
5. Choose **Plan** (`Tab` to it and `Enter`, or click). On the plan screen
   check the summary (2 new files), net/peak disk impact, the changes list,
   and the deletion list (empty for a fresh target). `Back`/`Esc` returns to
   Options; plan again.
6. Choose **Run update**. The working screen shows progress and a log; then the
   result screen reports both files written. Dismiss it with **OK** or `Enter`,
   and verify `a.txt` and `b.txt` exist in the target directory.
7. Optional install check: choose **Install** from the main menu, point the
   target at that same non-empty directory, and press **Check target and
   plan** on Options. The replace confirmation must appear; cancel it with
   `Esc` (the options page stays open), press **Check target and plan** again,
   and confirm with `Enter` (or **Replace**) to continue the install flow.

## Check include/exclude filters (opt-in)

1. Open **Update** for a local archive and continue to Options.
2. Enter `**/*.txt` in **Include filters** and an exclusion pattern such as
   `*.bin` in **Exclude filters** (whitespace-separated globs). Confirm the
   partial-install warning appears below the fields.
3. Choose **Plan**: the plan page shows the effective filter and warning, and
   lists only entries matching the filter; existing local files matching
   filtered-out archive entries are not proposed for deletion.
4. Choose **Run update** and verify only included entries were installed while
   excluded local files stayed untouched. Clear both fields for the default
   unfiltered behavior; invalid patterns are rejected before the target changes.
5. On a **Share code** source the filter fields are hidden and cleared; saved
   profiles in the CLI carry filters the same way.

## Check against a loopback torrent

1. In one terminal, serve the fixture archive from the local archive check:

   ```sh
   gameup seed GAME.ZIP
   ```

   This creates `GAME.ZIP.torrent` next to the archive and seeds it on port
   `6881`. Use `-p PORT` to pick another port.

2. In a second terminal run `gameup-gui` and choose **Update**.
3. Click the **Torrent** source-type tab and enter the path to
   `GAME.ZIP.torrent`; enter a target directory path and continue to Options.
4. On Options enter `127.0.0.1:6881` in **Extra peer addresses** (DHT and local
   peer discovery can stay off; the download/upload limits, max connections,
   and listen port fields load their defaults from settings and can be edited
   for this run). Choose **Plan**: the plan screen should list
   the two new files from the torrent metadata without downloading the whole
   archive.
5. Choose **Run update**. The working screen shows the torrent metadata line,
   piece progress, and the log; the result screen matches the local-archive
   result. Verify both files in the target directory and that the work
   directory is removed after dismissing the result.

## Check folder sharing and receiving a share code

1. Create a small folder fixture:

   ```sh
   mkdir -p SHARE_DIR/sub && echo alpha > SHARE_DIR/a.txt \
     && echo skip > SHARE_DIR/skip.txt && echo beta > SHARE_DIR/sub/b.txt
   ```

2. In a terminal seed it locally and copy the printed `Share code:` line:

   ```sh
   gameup share SHARE_DIR --exclude skip.txt --peer-ip 127.0.0.1 --port 6882
   ```

3. Run `gameup-gui` and choose **Share**. Type the path to `SHARE_DIR`, click
   **List files**, uncheck `skip.txt` (and optionally `sub` to check whole-folder
   exclusion), then click **Start sharing**. Verify the status page shows the
   share code, info-hash, peer address, SHA-256 fingerprint, content summary,
   **Copy** buttons, and live seeding status. Click **Stop sharing** to return
   to the menu.

4. Choose **Update**, click the **Share code** source-type tab, and paste the
   share code from step 2. Enter a new target directory, continue to Options,
   and choose **Plan**. Check the plan lists 2 new files, no `skip.txt`, piece
   counts, and disk impact. Choose **Run update**; after the result screen
   verify `a.txt` and `sub/b.txt` exist and `skip.txt` does not. Stop the CLI
   sender with `Ctrl+C`.

## Check the completion prompt and cleanup

1. Enable the opt-in prompt in `~/.config/gameup/settings.json`:

   ```json
   { "completion_prompt": true }
   ```

2. Run the loopback torrent check again. After dismissing the result, the
   **Work data** prompt appears. Choose **Keep for later** (click it, or
   `Tab`+`Enter`), or **Clean now** to remove the work data immediately.
3. Return to the main menu and open **Cleanup**. The kept work directory is
   listed; choose **Clean now** and confirm the dialog (`Enter` or click
   **Clean**). The screen reports the freed bytes and returns to the main menu.
   Reopening **Cleanup** shows no deferred cleanup data.

## Check verification and repair

1. Install or update a target from a small archive as above.
2. Modify one file in the target, delete another, and add an unrelated user
   file that is not in the archive.
3. Run `gameup-gui`, choose **Verify**, enter the source archive and target
   directory, click **Next: Options** (where torrent/share-code verify can set
   peers, DHT, LSD, and network limits/listen port), and click **Verify
   target**. The result page lists
   exactly the modified and missing files; the extra user file is not listed.
4. Click **Repair** (or press `Enter`). The page reports that the target is
   clean; confirm the archive files are restored and the extra user file is
   still present. Click **OK** to return to the menu and verify again to see
   the clean report.

## Check saved profiles

1. Save a profile from the CLI:

   ```sh
   gameup profile save demo --target-dir "/path/to/Target" --archive app.zip --prefix "App/" --manifest
   ```

2. Run `gameup-gui` and choose **Profiles**. The page lists `demo` with its
   source and target; with no saved profiles it shows an empty-state message
   and **Back** returns to the menu.
3. Select a profile (click or `ArrowUp`/`ArrowDown`) and click **Open for
   update** (or press `Enter`). The Options page shows the saved source,
   target, prefix, and options; choose **Plan** to reach the plan page, then
   run the update and confirm the result.
4. Reopen **Profiles**, select it, and click **Verify** (or press `V`) to run
   verification through the update flow. A profile whose source or target path
   disappeared shows a readable error page; **Back** returns safely.
5. Remove the profile with `gameup profile remove demo` and confirm it is gone
   from `gameup profile list`.
