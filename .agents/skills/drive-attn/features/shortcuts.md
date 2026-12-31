# Keyboard shortcuts

Almost everything a user does often in attn has a keyboard shortcut, and the user can change it. The cheat sheet lists the shortcuts. The editor, "Customize Shortcuts", lets the user record new keys for an action, unbind or reset that action, and choose which shortcuts the sidebar's dock shows as a reminder. A shortcut is either one key press with its modifiers, or a chord made of a first key press followed by a second key.

- **People:**
  - `ui.showShortcuts` opens the cheat sheet, as do "Keyboard shortcuts" in the palette and "View all shortcuts →" in What's new.
  - "Edit shortcuts" in the cheat sheet and "Customize keyboard shortcuts" in the palette open the editor.
  - The dock sits at the bottom of the desktop sidebar. Clicking a chip in the dock does nothing, because each chip only shows its key.
  - In their own shell, people run `attn settings` with `keybindings_config` for rebinds and the dock, or with `module.keys` for module command keys. Setting either to an empty value restores the defaults.
- **Agents:** agents run `attn settings` with `keybindings_config` and `module.keys`, and have no other command for shortcuts. The chief's onboarding tour names some default keys, and tells the chief to read `keybindings_config` and name the user's own keys instead.

## Differs

- **Profiles:** all profiles share one set of shortcuts and one dock, while the keys of module commands belong to one profile. Because attn shortcuts are shared across profiles, the editor refuses to give a module command a key that an attn shortcut already uses. When a later version of attn gives a shortcut that key by default, the module command keeps it and the shortcut shows as Unassigned in that profile. A shortcut that the user rebinds to that key, and a shortcut that attn requires, take it from the module command.
- **Flow:** the dock appears only in the desktop sidebar. Neither the rail nor the attention queue sidebar has a dock.
- **Linux:** on Linux, plain Ctrl plus a letter belongs to the shell, so the Linux defaults add Shift to the macOS key, or use Ctrl+Alt where the macOS key already has Shift. The editor refuses Super on Linux and Control on macOS.
- **Settings:** while `modules_enabled` is on, any module command that a person may run, that has a title and either needs no argument or asks for it in the palette appears in the editor ([modules.md](modules.md)). Each module command except the Board's `draw/open` starts without a key, and the cheat sheet lists a module command once it has a key. A shortcut of the user's or of attn that has the default key of `draw/open` keeps it.
- **Text fields and web pages:** when a text field has focus, attn lets the text field keep the keys of `terminal.toggleZoom`, `terminal.find`, `session.prev`, `session.next`, `session.details`, `markdown.sendAnnotations`, and `terminal.sendAnnotations` instead of running those shortcuts, and on macOS the key of `session.toggleSidebar` as well. A web page keeps those keys too, along with the keys of `session.toggleSidebar`, `ui.actionMenu`, `terminal.splitVertical`, and `terminal.labelIds` on both platforms. This rule follows the action, so it still holds after a rebind to another single key press. After a rebind to a chord, a web page no longer keeps the first key.
- **Chords:** the second key of a chord must follow within 600 ms. While attn waits for the second key, the next key press goes to neither the app nor the terminal, whatever key it is. The three shortcuts of the Machines tile's process table cannot be bound to a chord.
- **Shared keys:** three pairs of shortcuts share a single key press without the editor asking: closing a session and closing a tile, sending document notes and sending terminal notes, and opening a new terminal and opening a new browser tab. The shortcut for the tile that has keyboard focus wins.
- **Fixed keys in one place:** the keys inside a chat, the Asks panel, the overview, and arrange mode are fixed and do not appear in the editor. Inside each of those places, the fixed keys win over any shortcut with the same keys, and the editor does not warn about the conflict. The fixed keys of a review document and of markdown reading are the reverse: there the shortcut wins.
- **Reassign and Reset:** choosing "Reassign" takes the keys from the shortcut that previously held them and leaves that other shortcut unbound. Resetting the shortcut that took the keys does not give them back, so reset the unbound shortcut as well.
- **Restore Defaults:** "Restore Defaults" also unfolds the dock and removes the keys of the current profile's module commands. The Quick Capture key stays as it is.
- **Setting shortcuts from a shell:** attn checks only that `keybindings_config` is valid JSON, and ignores ids and shapes that attn does not know. Rebinding an action to another action's default keys takes those keys without asking. In the JSON, `null` unbinds an action, even one that the editor refuses to unbind, a chord has the shape `{"leader": …, "then": …}`, and `meta` stands for ⌘ on macOS and Ctrl on Linux.
- **Older versions:** action ids that attn once used for the desktop shortcuts still load. If both an older id and a newer id are set for the same action, the newer id wins.

## Traps

- The editor records only real key presses, which `bridge key` does not send. The checks that record shortcuts press keys with `xdotool`, so those checks fail on macOS for that reason, while the remaining checks run on both platforms.
- On Xvfb, no window has keyboard focus until you run `xdotool windowfocus --sync <id>`, using the window id from `bridge native_windows`.
- Send both keys of a chord in one `xdotool` call, because two `bridge key` calls can take longer than 600 ms.
- While a row is recording, that row captures every key press, so click the filter field before typing in it.
- While the cheat sheet or the editor is open, `bridge` cannot see the sidebar behind the dialog, so close the dialog before you check the dock.
- In a check, the `key` word presses the default key of an action id, so undo every rebind when the check ends. Calling `setting keybindings_config ""` at the start of a check puts the setting back afterward, even when the check fails.
- The cheat sheet is not a complete list: it leaves out `file.open`, `board.open` (the garden's board), `note.new`, `tile.popOut`, `browser.devTools`, and the notebook shortcuts except `note.open`. The editor lists all of them.
- The cheat sheet and the editor use older words for some actions, such as "pane" for a tile and "queue mode" for attention queue flow, and the two dialogs do not always use the same name for one action.
- Known fault: the cheat sheet uses one row for each family of nine desktop shortcuts and one row for the four shortcuts that walk the tiles. Because the cheat sheet builds each row from the family's first shortcut, rebinding `desktop.select1` alone to Ctrl+Alt+Y makes that row read Ctrl+Alt+1–9, even though desktops 2 to 9 keep their own keys.
- Known fault: the ⚠ mark in an editor row appears only on shortcuts without Ctrl, Alt, or ⌘. On Linux, plain Ctrl plus a letter, or Alt plus a letter, gets no ⚠ mark, yet still goes to the shell while a terminal has keyboard focus.
- Known fault: on Linux with a non-US keyboard layout, the editor records the key at that same physical position on a US keyboard. On a German keyboard, pressing Ctrl+Shift+Z records Ctrl+Shift+Y, and only pressing Ctrl+Shift+Y runs the shortcut.

## By hand

- **Recording on macOS:** this check needs real key presses in the macOS VM (`scripts/vm`). Record a shortcut with ⌘ on a row: the row shows the new key with "Customized", and that key runs the action after you close the editor. Record a shortcut with Control: the row refuses the key and says that Control is not available.
- **Quick Capture's key:** on macOS, the editor starts with the "Quick Capture · system-wide" section, whose shortcut works in every app ([quick-capture.md](quick-capture.md)).
- **macOS File menu:** "Stop Countdown" shows the keys of `session.cancelCountdown`. Rebind `session.cancelCountdown` and open the File menu again: the menu item shows the new keys. When `session.cancelCountdown` is bound to a chord, the menu item shows no keys.
- **Module keys in another profile:** bind a key to a module command, then switch to another profile. The key does nothing in the other profile. When you switch back to the first profile, the key runs the module command again.
