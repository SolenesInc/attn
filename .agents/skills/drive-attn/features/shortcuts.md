# Keyboard shortcuts

Keyboard actions are listed in a cheat sheet and rebindable; many palette commands have no shortcut. The cheat
sheet shows the keys by category. The editor lets the user rebind an action by
recording a combination or a two-step chord, warns when the keys belong to
another action, and resets or unbinds an action. It also lets the user choose
which shortcuts the sidebar's dock shows as key hints. A module's titled
commands can take shortcuts too. attn's rebinds and the dock are one home
setting, and the module commands' shortcuts are a setting of each profile, so
they follow the user to every window and survive restarts.

## Sub-features

- `cheatsheet`: every shortcut by category, with its keys, and the vim keys documents read by and lists move by while `vim_mode_enabled` is on ([markdown.md](markdown.md)).
- `shortcut-editor`: rebind by recording keys, reset one, unbind one, or restore every default. On macOS it opens with the "Quick Capture · system-wide" section, whose global shortcut records there ([quick-capture.md](quick-capture.md)).
- `conflicts`: the editor asks to Reassign when another action holds the keys, and refuses keys that a required action holds. A module's command cannot take a key of attn's own, because that key is every profile's.
- `protected`: Settings, Keyboard shortcuts and Quit can be rebound but never unbound.
- `chords`: a leader combination, then one key, within 600 ms.
- `dock`: the shortcuts the sidebar dock shows, in order, and the dock hidden or shown.
- `linux-bindings`: Linux defaults use Ctrl+Shift where macOS uses ⌘, Ctrl+Alt where macOS already has Shift, and Ctrl+Alt+Shift+arrows for carry and send.
- `module-keys`: behind `tile_calls_enabled`, each module with titled commands has its own section in the editor, and the cheat sheet lists the ones that have keys under "Modules". They start with no keys, and attn's own shortcut wins when both hold the same. Kept per profile in `module.keys`.
- `keybindings-setting`: rebinds and the dock as the home setting `keybindings_config`, read and reset from a shell.

## How to get to it

### People

- ⌘/ (`ui.showShortcuts`, `native/crates/attn-app/src/keymap.rs`) opens and closes the cheat sheet, `shortcuts-dialog` (`native/crates/attn-app/src/cheat_sheet.rs`). The cheat sheet's "Edit shortcuts" button, `shortcuts.edit`, opens the editor.
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `keyboard-shortcuts` ("Keyboard shortcuts") and `customize-shortcuts` ("Customize keyboard shortcuts").
- What's new: "View all shortcuts →", `whats-new.shortcuts`, on every step opens the cheat sheet (`native/crates/attn-app/src/whats_new/mod.rs`).
- The editor, `shortcut-editor-dialog` (`native/crates/attn-app/src/shortcut_editor.rs`), has "Filter shortcuts", and per row the key button to record, "Record a chord", ☆ "Add to dock" or ★ "Remove from dock", ↺ to reset, ✕ to unbind, and the badges Customized, Required and Needs terminal. It also has a Dock section with "Move <label> up", "Move <label> down" and a remove button per docked shortcut, and "Restore Defaults".
- The sidebar's dock: chips for the docked shortcuts, each with its keys, and "Hide dock" or "Show dock", `sidebar.dock.toggle` (`native/crates/attn-app/src/sidebar/dock.rs`). See [sidebar.md](sidebar.md) for the sidebar.
- After a chord's leader, a hint shows "<keys> then…" until the second key or the timeout (`native/crates/attn-app/src/shell.rs`).
- Their own shell: `attn settings get keybindings_config` reads the rebinds and the dock as JSON, and `attn settings set keybindings_config ""` restores every default ([settings.md](settings.md)).

### Agents

None as a verb. An agent can only read or reset `keybindings_config` as a setting, see [settings.md](settings.md). The Chief's onboarding prompt (`internal/prompts/content/skills/attn/references/onboarding.md`) names ⌘K, ⇧⌘K, ⌘, and ⌘/, points the user to "Customize keyboard shortcuts" and has the Chief read `attn settings get keybindings_config`.

## Driving it

On macOS, recording reads physical keys, so drive it with system input in the macOS VM.

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"home"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`.
- Run `./attn settings set keybindings_config ""`.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-shortcuts.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- The editor's recorder hears only physical keys, and `bridge key` sends logical ones, so record with `xdotool` on Linux and real keys in the macOS VM (`scripts/vm`, where Cmd+/ opens the cheat sheet). The steps below use Linux keys: take the main window's `id` from `bridge native_windows` where `label` is `main`, and run `xdotool windowfocus --sync <id> key <keys>`.

- **Read a binding.** `./attn settings get keybindings_config` prints an empty line on a fresh instance.
- **The cheat sheet with its shortcut.** Send `ctrl+shift+slash`: `bridge wait '{"target":{"key":"shortcuts-dialog"}}'` answers, and `bridge find '{"target":{"key":"shortcut.ui.showShortcuts"}}'` reads "Keyboard shortcuts, Ctrl+Shift+/". Each row is keyed `shortcut.<action id>` and named for its action and keys. The rows scroll in `shortcuts.list`: `bridge scroll '{"target":{"key":"shortcuts.list"},"dy":5000}'` or sending `End` brings the last App row, `shortcut.app.quit`, inside the list's bounds, and sending `Home` takes the list back to the top. Send `ctrl+shift+slash` again: `bridge wait '{"target":{"key":"shortcuts-dialog"},"gone":true}'` answers.
- **The cheat sheet from the palette.** Press `mod+alt+k`, run `bridge type '{"text":"Keyboard shortcuts"}'`, wait for `palette.row.command:keyboard-shortcuts` and press `Enter`: `shortcuts-dialog` answers. Press `Escape`.
- **The cheat sheet from What's new.** Press `mod+alt+k`, type `whats new` and press `Enter`: `whats-new-dialog` shows. Press `whats-new.shortcuts`: the tour closes and `shortcuts-dialog` answers ([home.md](home.md)).
- **The editor from the cheat sheet.** With the cheat sheet open, press `shortcuts.edit`: `shortcut-editor-dialog` answers, the cheat sheet goes, and `shortcut-editor.filter` holds the keyboard. Press `Escape`.
- **The editor from the palette.** Press `mod+alt+k`, type `Customize keyboard shortcuts`, wait for `palette.row.command:customize-shortcuts` and press `Enter`: `shortcut-editor-dialog` answers.
- **Rebind.** `bridge type '{"target":{"key":"shortcut-editor.filter"},"text":"Keyboard shortcuts"}'`, press `shortcut-editor.keys.ui.showShortcuts` and send `ctrl+shift+y`. `shortcut-editor.badge.ui.showShortcuts.customized` and `shortcut-editor.reset.ui.showShortcuts` answer, and `./attn settings get keybindings_config` prints JSON whose `overrides` holds `ui.showShortcuts`. Press `shortcut-editor.done`, then send `ctrl+shift+y`: the cheat sheet opens and its row reads "Keyboard shortcuts, Ctrl+Shift+Y". Close it and send `ctrl+shift+slash`: `shortcuts-dialog` stays absent.
- **Conflicts.** Open the editor, filter to `Keyboard shortcuts`, press the key button and send `ctrl+alt+b`: `shortcut-editor.pending.text` names “Toggle sidebar”, with `shortcut-editor.reassign` and `shortcut-editor.cancel` beside it. Press Cancel: `shortcut-editor.pending` goes and `keybindings_config` is unchanged. Press the key button and send `ctrl+shift+comma`: `bridge wait '{"target":{"role":"alert"}}'` reads "Ctrl+Shift+, is reserved by “Settings” and can’t be reassigned." Press `shortcut-editor.filter` to stop recording.
- **A chord.** Press `shortcut-editor.chord.ui.showShortcuts` and send `ctrl+shift+y`: `shortcut-editor.then.lead` answers. Send `j`: `keybindings_config` holds a `then` for `ui.showShortcuts`. Close the editor and send `ctrl+shift+y j` in one `xdotool` call, so both keys land within the chord's window: the cheat sheet opens.
- **Unbind and reset.** Filter to `Toggle sidebar` and press `shortcut-editor.unbind.session.toggleSidebar`: `overrides` holds `session.toggleSidebar` as `null`, and `sidebar.dock.chip.session.toggleSidebar` goes. Press `shortcut-editor.reset.session.toggleSidebar`: the override goes and the chip is back.
- **The dock.** With an empty filter, `shortcut-editor.dock.list` lists the docked shortcuts, `shortcut-editor.dock.terminal.splitVertical` first. Press `shortcut-editor.dock.down.terminal.splitVertical`: `keybindings_config`'s `dock.items` holds `terminal.splitVertical` second. Press `shortcut-editor.dock.up.terminal.splitVertical`: it is first again. Press `shortcut-editor.dock.remove.session.toggleSidebar`: it leaves `dock.items` and the sidebar's `sidebar.dock.chip.session.toggleSidebar` goes. Press `shortcut-editor.dock-pin.session.toggleSidebar`, the row's star, named "Add to dock": the chip is back, last, and the star reads "Remove from dock". Close the editor. Press `sidebar.dock.toggle`, named "Hide dock": it reads "Show dock" and `keybindings_config` holds `"collapsed":true`. Press it again to show the dock.
- **A module's command.** With a titled command as in [modules.md](modules.md), press `shortcut-editor.keys.module.<module>/<command>` and send `ctrl+alt+y`: `./attn settings get module.keys` prints it. Close the editor and send `ctrl+alt+y`: `notice.text` says how the command ended.
- **Restore Defaults.** Rebind any row, then press `shortcut-editor.restore`: no `.badge.<id>.customized` is left, `keybindings_config` holds empty `overrides`, and `dock.items` is the default dock again. Send `ctrl+shift+slash`: the cheat sheet opens.
- **Restore from the shell.** `./attn settings set keybindings_config ""` prints `keybindings_config = ` and the default keys work again.
- **Proof.** In `$P`, keep `./attn settings get keybindings_config` after each change, with its exit code, `bridge find` of the cheat sheet row before and after the rebind, the pending text and the refusal, and `bridge shot '{"path":"<P>/shortcut-editor.png"}'` with the editor open on the customized row, `<P>` written out. Name each file for its way in, such as `shortcuts-palette-editor.png`.

## Contexts

- **Durability across restarts**: rebinds and the dock live in the daemon's `keybindings_config` and come back after any restart, in every window.
- **Linux**: plain Ctrl and a letter belong to the shell, so app actions default to Ctrl+Shift, or Ctrl+Alt where the macOS binding already has Shift (`ui.showShortcuts` is Ctrl+Shift+/; carry and send use Ctrl+Alt+Shift+arrows). The editor stores a recorded ⌘ as the accelerator, which is Ctrl on Linux.
- **Profiles**: one set of shortcuts and one dock serve every profile, except the shortcuts of modules' commands, which each profile keeps for its own modules.
- **Keyboard and native input**: on macOS the app adds File menu items "Stop Countdown", "Close Pane", "Pop Out or Bring Back Tile", and "Quick Capture". "Stop Countdown" follows `session.cancelCountdown` and the window hears it first, and the app keeps ⌘W from Window > Close. While a row records, app shortcuts pause so Ctrl+Shift+, records instead of opening Settings. A focused field keeps `terminal.toggleZoom`, `terminal.find`, `session.prev`, `session.next`, `session.details`, and the send-annotations keys (and ⌘B on macOS). On macOS, shortcut rows refuse Control, while the Quick Capture global shortcut accepts Control and defaults to ⌃⌥⌘Space ([quick-capture.md](quick-capture.md)). In review documents, saved app shortcuts take precedence over reading keys when applicable, while Escape, the verdict picker, name labels, and navigation result lists keep their keys ([markdown.md](markdown.md)). Bindings with Shift (or ⌥ on macOS) match the physical key so non-US layouts like Swedish (⌥8) and German (⌥5) work predictably.
- **Compatibility across versions**: `board.open` keeps its id, so saved rebinds of the garden's key still apply. Rebinds saved under the desktop switch keys' earlier ids load under `desktop.select1` to `desktop.select9`, and the app drops ids that no longer exist. The app reads the rebinds the Tauri app saved.
- **Flow**: ⌘↑ and ⌘↓ (`session.prev`, `session.next`) move between desktops in desktop flow and between agents in the attention queue in attention queue flow. The cheat sheet notes both.

## Tests

- Wire: `native/crates/attn-app/tests/wire/keys.rs`, `native/crates/attn-app/tests/wire/shortcut_editor.rs`, `native/crates/attn-app/tests/wire/module_titled.rs`.

## Gotchas

- `bridge key` sends logical keys, which the editor's recorder does not hear. Record through `xdotool` or real keys. `bridge run` dispatches an action without its keys, so use it only as setup.
- A chord fires only when its second key comes within 600 ms of the leader. Send both keys in one `xdotool` call. The "then…" hint is gone before a later read arrives.
- The palette stays shut while Settings or the cheat sheet is open, so close them before a palette step.
- Chips for split, zoom and new-session shortcuts appear in the dock only while an agent is shown.
- Typing in the editor's filter while a row records would record the keys. Press the filter first. The press stops the recording.
- Working but wrong: the cheat sheet and the editor label the same actions differently in places, and keep older words for tiles and attention queue flow.
