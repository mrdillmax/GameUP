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
driven headlessly with keyboard and mouse events).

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
- **Back:** `Esc` goes back from Setup, Options, Plan, Error, and Cleanup to
  the previous screen, the same as the **Back** button.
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
   peer discovery can stay off). Choose **Plan**: the plan screen should list
   the two new files from the torrent metadata without downloading the whole
   archive.
5. Choose **Run update**. The working screen shows the torrent metadata line,
   piece progress, and the log; the result screen matches the local-archive
   result. Verify both files in the target directory and that the work
   directory is removed after dismissing the result.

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
