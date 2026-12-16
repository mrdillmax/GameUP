# TUI manual checklist

This checklist is for anyone verifying the GameUP interactive terminal UI by
hand. Running `gameup` without a subcommand starts the TUI; update, install,
and cleanup are all reachable from the main menu without memorizing CLI
flags. Planning is a step inside the Update and Install flows, not a menu
item. The automated equivalents live in
`tests/tui_model.rs`, `tests/tui_view.rs`, and `tests/tui_pty.rs`.

## Keys

| Key | Action |
| --- | --- |
| `Enter` | Activate the selection, continue, or start. In dialogs it answers "no" (the safe choice). |
| `Esc` | Back one step; closes dialogs. Ignored during a run. |
| `q` | Quit from the menu; back from Help and Cleanup; closes Result and Error. |
| `Up`/`Down` or `j`/`k` | Move the selection. `j`/`k` work on the menu and options screens; on the Peers row they are text input. |
| `Tab` | Source screen: switch Archive/Torrent mode. Plan screen: switch the Changes/Deletions section. |
| `Space` | Toggle a checkbox; keep or unkeep a deletion row. |
| `PageUp`/`PageDown` | Scroll the plan and help lists. |
| `Left`/`Right`/`Home`/`End` | Move the text cursor in inputs. |
| `Backspace`/`Delete` | Edit the text at the cursor. |
| `Ctrl+C` | Quit when nothing is running; ignored during a run (a run cannot be cancelled mid-flight). |

## Mouse

| Control | Action |
| --- | --- |
| Click | Menu rows, source tabs, checkboxes, list rows, and buttons. |
| Click in an input | Place the text cursor. |
| Wheel | Scroll the plan and help lists. |
| **Yes** / **No** | Answer confirmation dialogs. |

Buttons follow the keyboard: **Continue**, **Start**, and **OK** behave like
`Enter`; **Back** behaves like `Esc`. On the post-run prompt, **Clean now**
answers `y` and **Keep** defers the work data like `n` (there `Enter` is the
safe "no", like in the confirmation dialogs); on the Cleanup screen,
**Clean now** behaves like `Enter`.

## Confirmations

GameUP asks before anything that can lose data or run non-atomically:

- Low-space mode, which removes old files before writing new ones (the
  dialog warns that it is non-atomic).
- Installing over a non-empty target directory.
- Deleting local files that are absent from the archive.
- Removing deferred cleanup data.

Answer with `y`/`Y` for yes and `n`/`N`, `Esc`, or `Enter` for no. `Enter`
is deliberately the safe "no".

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

4. On the options screen, move down to the **Peers** row (the last row) and
   type `127.0.0.1:6881`. Press `Enter` to start.

5. Confirm the working screen shows the torrent metadata line and piece
   progress, and that the run ends with the same result as the local-archive
   check.

## Check cleanup

After keeping a torrent run's work data (the post-run prompt, enabled with
`completion_prompt` in `~/.config/gameup/settings.json`), open **Cleanup**
from the main menu: the deferred items are listed, and `Enter` plus a `y`
confirmation removes them.
