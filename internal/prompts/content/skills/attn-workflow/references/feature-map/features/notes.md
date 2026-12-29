# Notes

Notes stores short lines you want to keep in one list shared by every terminal on the machine.

- **People**: `notes add`, `notes ls`, and `notes remove` in a shell. The tray icon's menu shows the last five notes.
- **Agents**: the same three commands.
- **Triggers**: at midnight, `notes` archives notes older than 30 days.

## Differs

- **Two machines**: each machine has its own list. Nothing syncs.
- `notes remove` matches only the whole note.

## Traps

- `notes add` prints "saved" before the note is on disk. Wait for the note in `notes ls`.
- Without `NOTES_FILE`, `notes` writes to the user's own list.

## By hand

- **Tray icon**: no harness reaches the menu. On a desktop session, add a note, open the menu, and confirm that the note appears at the top.
- **Midnight archive**: `notes` has no fake clock. On a disposable machine with a note older than 30 days, set the clock past midnight. Confirm that `notes` archives the note and no longer lists it in `notes ls`.
