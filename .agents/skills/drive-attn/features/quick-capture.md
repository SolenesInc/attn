# Quick capture

Send a message with attachments to the chief, a crew member, or any agent
session from anywhere. On macOS, a global shortcut opens a small panel over
whatever app the user is in: write a note, attach files or screenshots, pick the
chief or a crew member, and press Enter. attn types the message into that
agent's conversation as the user's message, starting a session for a member
between sessions first. The panel keeps a draft between openings and lists
recent messages with read status. A paired program sends with `attn send`
without the panel.

## Sub-features

- `capture-shortcut`: the global shortcut that opens the panel from any app, ⌃⌥⌘Space by default in production and unbound on a named instance, rebindable or off.
- `capture-panel`: the floating panel with the message field, mailbox picker, Enter to send, and Escape to hide.
- `capture-mailbox`: send to the chief, a crew member, or (via `attn send`) any live agent session; shells are refused.
- `capture-files`: attach files and images by paste or drop for the agent to save with `attn agent attachment`.
- `capture-draft`: unsent text, the mailbox and attached files survive hiding the panel, restarting the app, and a lost connection.
- `capture-history`: recent messages marked "Read" once retrieved from the inbox, or "Sent" before retrieval (and again if a Claude mod returns the ring).
- `capture-delivery`: deliver the message as user input to the mailbox's session, starting a session for a member between sessions.
- `capture-guidance`: session instructions telling the chief and crew members how to handle Quick Capture messages.
- `capture-send`: let a paired program send files and a message to any live session, local or on an outpost, with `attn send`.
- `capture-senders`: pair a program through an in-app approval dialog, and list or remove paired senders.

## How to get to it

### People

- Global shortcut (`capture.shortcut` setting, `native/crates/attn-app/src/quick_capture/shortcut.rs`, `native/crates/attn-app/src/shortcut_editor.rs`): ⌃⌥⌘Space by default in production and unbound on named instances (conflicts are refused, keeping the previous binding). Rebind or disable under **Keyboard shortcuts → Quick Capture · system-wide** (`shortcut-editor.capture`: `shortcut-editor.capture.chosen`, Change `shortcut-editor.capture.keys`, Reset, Turn off `shortcut-editor.capture.off`).
- macOS menu: File → Quick Capture (`native/crates/attn-app/src/lib.rs`, no key equivalent).
- Quick Capture panel (`native/crates/attn-app/src/quick_capture/view.rs`, `quick_capture/mod.rs`): centers on the pointer's screen on open; message field (`capture.message`), mailbox picker "To: `<mailbox>`" (`capture.to`, ⌘K, list `capture.mailboxes`), ⌘1–⌘4 for the first four mailboxes, Enter to send, Shift+Enter for newline, ⌘W or Escape to hide (Escape closes list, then history, then panel), "Recent messages" (`capture.recent`, history `capture.history`), and file chips (`capture.files`, remove button `capture.file.<id>.remove` "Remove `<name>`").
- Sender approval dialog (`sender-pairing-dialog`, `native/crates/attn-app/src/sender_pairing.rs`): opens over the main window on a pairing request with the profile name, 4-digit code (`sender-pairing.match.code`), Deny (`sender-pairing.deny`, initial focus), Allow (`sender-pairing.allow`), and error line (`sender-pairing.error`). Escape or clicking outside leaves the request waiting.
- **Settings → Clients** (`native/crates/attn-app/src/settings/senders.rs`): lists paired programs with their kind, paired and last-used times, and Revoke. It also lists MCP clients ([external-mcp.md](external-mcp.md)).
- Where people see what agents do: the message appears as typed text in the recipient's terminal, and history marks it "Read" once retrieved.

### Programs

- `attn send` (`cli/attn/src/commands/send.rs`, `rust/attnd/phones/src/senders.rs`):
  - `pair --name <name> [--json]`: requests approval in the app, printing the 4-digit code then the token once.
  - `<session> --token-stdin [--file <path>]... [-m <text>] [--json]`: uploads attachments and sends a capture to that session.
  - `sessions --token-stdin [--json]`: lists live agent sessions of the paired sender's profile (excluding shells) with `last_focused_at`.
  - `senders [--profile <name|id>] [--json]` and `unpair <name|id> [--profile <name|id>]`: list and remove a profile's paired senders.

### Agents

- `attn agent attachment <attachment-id> --out <path>` (`rust/attnd/agents/src/commands_agent.rs`, MCP tool `agent_attachment`; legacy `<capture-id> <attachment-id>` form also works): saves an attached file to disk. Agents receive quick captures rather than sending them.
- Prompts: quick capture instructions for the chief and crew members (`internal/prompts/content/session/quick-capture.md`), plus message formatting templates (`session/quick-capture-item.md`, `quick-capture-file.md`, `quick-capture-file-saved.md`).

### Triggers

- Sending a capture delivers it immediately as user input without the 📬 line, starting a session first if the chosen crew member is between sessions (`rust/attnd/asks/src/quick_captures.rs`, `rust/attnd/agents/src/inbox_delivery.rs`).

## Driving it

Preconditions:

- Run on macOS, in the macOS VM: the panel, the global shortcut, the File menu and sending need system input and focus, which a shared Mac forbids. Install the instance with `scripts/vm up`, or `make install INSTANCE=<name>`, and launch it as [../SKILL.md](../SKILL.md) says.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-quick-capture.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Make a crew member, Fern, as [crew.md](crew.md)'s preconditions say: its home in the instance's `crew/fern` with a `CHARTER.md` before the daemon starts. Then run `./attn settings set codex_terminal_executable "$(node -p "require.resolve('./app/scripts/real-app-harness/mockAgent.mjs')")"` and `./attn crew set fern --cwd $C --agent codex`, where `$C` holds this fixture as `$C/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "attn agent attachment", "actions": [
    {"type": "capture", "name": "attachment", "pattern": "attn agent attachment (\\S+)"},
    {"type": "attn", "args": ["agent", "attachment", "{{attachment}}", "--out", "<P written out>/received.png"]},
    {"type": "reply", "text": "got the capture"}]},
  {"includes": "sent through Quick Capture", "actions": [
    {"type": "capture", "name": "message", "pattern": "sent through Quick Capture[^\\n]*\\n([^\\n]+)"},
    {"type": "exec", "cmd": "printf", "args": ["got the capture: %s\\n", "{{message}}"]}]}
]}
```

- Replace `<P written out>` with the proof folder's absolute path. Fern starts between sessions. Run `./attn settings set codex_terminal_executable ""` when you are done.
- In the VM, `scripts/vm drive` reaches only the main window. Run the bridge in the guest for the panel: `scripts/macvm exec env ATTN_HARNESS_INSTANCE=<name> ATTN_HARNESS_BIN=/Users/admin/Applications/attn-<name>.app/Contents/MacOS/attn node /Users/admin/h/<name>/app/scripts/real-app-harness/ui-automation-cli.mjs --capture <action> '<json>'`, and run the instance's CLI as `scripts/macvm exec env ATTN_INSTANCE=<name> <that attn> …`. `<name>` is the instance `scripts/vm up` prints.
- The panel is a window of its own with its own automation server. `bridge --capture` reaches it: `bridge --capture state '{"of":"capture"}'` reads the `capture` slice (visible, `nativeFocused`, `focused`, `captureId`, text, mailbox, view, files, `attachmentCount`, `imageCount`, `settled`, `fontScale`, error and `recentRows`), `bridge --capture run '{"name":"dismiss"}'` hides the panel, and `find`, `wait` and `press` take its element keys. The main window's `bridge run '{"name":"capture.shortcut=<binding>"}'` binds the shortcut, and `bridge state '{"of":"capture-shortcut"}'` reads `{binding, error}`. `docs/internal/native-app.md` lists the actions.
- The repository's input driver (`app/scripts/real-app-harness/InputDriver.swift`) posts keys to the whole system, as the `native-quick-capture` scenario does. In the VM, compile it in the guest, where it has Accessibility, and call it as `input_driver`. It returns once the system has delivered every key and click it posted, so read the slice right after it. Its key names are lowercase: `escape`, `enter`, `arrowdown`, `a`. It has no Backspace.
- A native click on the panel lands on its window, so aim it at an element: read `rect` of the element and of `{"key":"capture"}` with `bridge --capture find`, and click `input_driver --bundle-id <app> click --no-activate --window-title "Quick Capture" --relative-x <x> --relative-y <y>` at the element's center as a fraction of the panel.

- **Bind the shortcut from the shell.** Run `./attn settings set capture.shortcut Control+Alt+KeyB`. `bridge state '{"of":"capture-shortcut","expect":{"binding":"Control+Alt+KeyB"}}'` returns it. `./attn settings set capture.shortcut ""` turns it off, and the slice shows `binding: ""`. `bridge run '{"name":"capture.shortcut=Shift+KeyB"}'` is refused with `Use Command, Control or Option with another key for a system-wide shortcut.`, and the binding stays.
- **Rebind in the shortcut editor.** Open the palette with `bridge key '{"chord":"mod+shift+k"}'`, `bridge type '{"text":"Customize keyboard shortcuts"}'` and `bridge key '{"chord":"enter"}'`. `bridge wait '{"target":{"key":"shortcut-editor.capture"}}'` finds the "Global Quick Capture shortcut" region. `bridge press '{"target":{"key":"shortcut-editor.capture.keys"}}'` (Change) starts recording. The recorder reads physical keys, which `bridge key` does not send, so bring attn to the front (`input_driver --bundle-id <app> activate`) and press `input_driver global_key --key j --modifiers control,option,command`. The capture-shortcut slice and `./attn settings get capture.shortcut` show `Super+Control+Alt+KeyJ`, and `shortcut-editor.capture.active` reads `Active: Super+Control+Alt+KeyJ`. `bridge press '{"target":{"key":"shortcut-editor.capture.off"}}'` turns it off and empties the setting. Bind Control+Alt+KeyB again for the steps below and close the editor with Escape.
- **Open with the global shortcut.** Bring another app to the front and note `input_driver frontmost`. Run `input_driver global_key --key b --modifiers control,option`. `bridge --capture state '{"of":"capture","expect":{"visible":true,"focused":true}}'` returns, and `input_driver frontmost` prints the same app as before: the panel opens over it and leaves it in front.
- **Hide with Escape.** `input_driver global_key --key escape`, then `bridge --capture state '{"of":"capture","expect":{"visible":false}}'`. The app that was in front stays there.
- **Open from the File menu.** `input_driver menu --bundle-id <app> --path "File>Quick Capture"`. The slice shows `visible: true`. The menu makes attn the active app.
- **Write.** Open the panel with the shortcut and type with `input_driver global_text --text "Check the drive notes."`. The slice shows the text, and ⌘A before typing replaces a draft.
- **Pick a mailbox with ⌘1 to ⌘4.** The roster lists the chief first, then the profile's members. `input_driver global_key --key 2 --modifiers command`: the slice shows `mailbox: "fern"`. ⌘1 picks `chief`. ⌘3 and ⌘4 do nothing while the roster has two mailboxes.
- **Pick with ⌘K.** `input_driver global_key --key k --modifiers command` opens the list: `bridge --capture wait '{"target":{"key":"capture.mailboxes"}}'` finds it, with Chief ⌘1 and Fern ⌘2. ↓ (`arrowdown`) and Enter pick Fern and close the list.
- **Paste a file.** `osascript -e "set the clipboard to (read (POSIX file \"$PWD/docs/banner.png\") as «class PNGf»)"`, then `input_driver global_key --key v --modifiers command`. The slice shows `attachmentCount: 1`, `imageCount: 1`, `settled: true`.
- **Drop a file.** The drop needs an app to drag from: launch the `CaptureFixture.app` a `native-quick-capture` run built, with `CAPTURE_FIXTURE_DIR` set to a folder, wait for `fixture-ready` there, bring it to the front, open the panel and run `input_driver --bundle-id <fixture> drag_between --relative-x 0.1 --text <app>`. The slice counts one more image.
- **Send.** The drag leaves the fixture in front, and the panel takes the keyboard back: the slice shows `nativeFocused: true` and `focused: true`. Press `input_driver global_key --key enter`. The slice shows `visible: false` and `attachmentCount: 0`. Fern was between sessions, so attn starts a session first: `./attn crew list` shows Fern in session, and `./attn agent peek fern` shows `Saved file to <P>/received.png` and `got the capture`. `file "$P/received.png"` identifies the PNG.
- **Recent messages.** Reopen the panel and `bridge --capture press '{"target":{"key":"capture.recent"}}'`. `bridge --capture state '{"of":"capture","expect":{"view":"recent","recentRows":{"$some":{"text":"Check the drive notes."}}}}'` returns `recentRows` with the message, its `captureId` and `read`. Escape goes back to compose.
- **Restart with a draft.** ⌘A, type `Draft for later`, paste an image as **Paste a file** does, and press Escape. Quit the app (`osascript -e 'quit app "attn-<name>"'`) and launch it again. The capture-shortcut slice shows Control+Alt+KeyB again, and the reopened panel shows `text: "Draft for later"` and `imageCount: 1`. The app restarts a daemon you stop, so `a_draft_with_files_written_without_a_connection_survives_a_restart_and_goes_up_after` proves the offline case.
- **Delivery to the chief, guidance at launch, and the other program commands.** These run through the CLI and the daemon: send with the Chief picked (⌘1) and peek on the Chief; `grep -c "The user can send you messages from Quick Capture" $C/.attn-mock-agent/*.jsonl` prints 1 for Fern's session and 0 for a plain agent's; `./attn send`, `sessions`, `senders` and `unpair` as [Programs](#programs) lists them.
- **Pair a program.** `./attn send pair --name Probe --json > $P/pair.out &`. `bridge wait '{"target":{"key":"sender-pairing-dialog"}}'` returns the dialog named `Allow “Probe” to send messages as you?`, and `bridge find '{"target":{"key":"sender-pairing.match.code"}}'` names the `code` on the first line of `$P/pair.out`. `bridge press '{"target":{"key":"sender-pairing.allow"}}'` closes the dialog, and the second line of `$P/pair.out` carries the `token`. Pair a second program and press `sender-pairing.deny`: `attn send pair` fails with `the user denied pairing "<name>"`. Settings → Clients lists Probe as a paired sender.
- **Proof.** In `$P`, keep each step's commands with their output and a screenshot of the guest's screen (`screencapture -x` in the guest; `scripts/vm shot` captures only the main window). Keep `input_driver frontmost` before and after each opening, `./attn crew list` and `./attn agent peek fern` after the send. Name each file for its way in, such as `04-global-shortcut.txt`.

## Contexts

- **Durability across restarts**: the daemon keeps one draft for each profile. Each change goes first to the app's `<data-dir>/drafts/<profile>/quick_capture/<profile>/` and stays there until the daemon has it, so a capture is written, with files, also while the app has no connection. A dropped file stays where it is until its upload ends, so one moved away before that cannot be sent. A send that a quit or a lost connection cut off is checked with the daemon before it can go again. The shortcut binding survives app restarts; sent messages persist as durable inbox items.
- **Linux**: the panel, global shortcut, and File menu item are macOS only, and `native-quick-capture` skips Linux. Inbox delivery, `attn agent attachment`, and `attn send` pairing/sending (the approval dialog runs in the Linux app) work on Linux.
- **Outposts**: `attn send` targets outpost sessions by id, and `attn agent attachment` fetches files from the home daemon. Paired senders belong to the profile shown in the app when approved.
- **Flow**: in attention queue flow, a capture makes the run it starts or reaches the user's, so the agent's stop opens a turn even with quiet notifications on. A chief never owes a turn.
- **Profiles**: drafts are kept per profile, the panel offers the active profile's chief and crew members, and `attn agent attachment` reads files only from the session's profile (outside a session, pass `--profile`).
- **Performance and idle cost**: the panel opens with the message field focused (VM opening latency recorded in `opening-latency.json`: 45 ms min, 97 ms median, 527 ms max over 17 openings, 2026-11-16). Check rendering changes with `docs/internal/perf-testing.md`.
- **Harnesses**: captures are typed in the user's voice in every harness, so harness auto-mode reviewers treat approvals in them as the user's.
- **Keyboard and native input**: the global shortcut, Enter, Shift+Enter, ⌘K with arrows and Enter, ⌘1–⌘4, Escape, and app text-size shortcuts reach every action. The message field keeps focus while the panel is open, including after clicks inside the panel, and yields focus on clicks outside its controls.
- **Accessibility**: while the mailbox list is open, the message field names the highlighted mailbox as its active descendant (`capture.mailbox.<id>`) and the list captures ↑, ↓, Home, End, Return, Space, Tab, and Escape so Return selects a mailbox instead of sending. Tab moves through Send, Recent, and file/history buttons ("To" stays out of Tab order); Space activates the focused button and Return sends outside lists. Removing a file returns focus to the message field; Recent messages focuses "Back to draft".

## Tests

- Wire: `internal/daemon/quick_captures_wire_test.go`, `internal/daemon/quick_capture_drafts_wire_test.go`, `native/crates/attn-app/tests/wire/quick_capture.rs`, `native/crates/attn-app/tests/wire/sender_pairing.rs`, `native/crates/attn-app/tests/wire/settings/senders.rs`.
- Stack: `cmd/attnd/quick_captures_stack_test.go`, `cmd/attnd/attachments_upgrade_stack_test.go`, `cmd/attnd/send_stack_test.go`.
- Scenario: `native-quick-capture` (macOS only; it reports what it found broken in the panel together at its end).

## Gotchas

- A named instance starts with no shortcut, because only production defaults to ⌃⌥⌘Space: bind one before looking for the panel.
- Opening the panel, a drag on it and a `click --no-activate` leave the other app in front. A `click` without `--no-activate` makes attn the active app first, as switching to attn would, and Escape then hands the keyboard back through activation (`handBack: "returned"`).
- On a shared Mac, only the shell binding runs. The editor's recorder reads physical keys, the global shortcut is system-wide input and the File menu item is in the menu bar, so everything else runs in the VM. The guidance step still runs once a member's session starts. The editor's "Reset" binds ⌃⌥⌘Space, and a running production attn already holds that key. Leave "Reset" to the VM.
- `bridge` reaches the main window; `bridge --capture` reaches the panel. Neither sends physical keys or presses outside the app: the input driver presses the global shortcut, the File menu item and the editor's recorder keys, and drags files in from the fixture app.
- After a send, attn hides the panel and resets its mailbox to chief. Reopen the panel before reading history and select Fern again before a later send intended for the member.
- The attachment turn must precede the generic Quick Capture reply in the fixture. The first matching turn wins, so a reply alone never retrieves the file.
- Mock `reply` text is literal. The fixture uses `exec` with `printf` to echo the captured message. The `exec` action expands captures in its arguments.
- `input_driver global_key` posts to the whole system. While no shortcut is bound, ⌃⌥B lands in the app in front, such as the terminal you drive from. Bind the shortcut first.
- The app refuses a shortcut another app or macOS holds with `Cannot register <binding>: ... Previous shortcut remains active.`, naming the owner when Rune can tell, and keeps the previous one.
- `bridge --capture state` waits for the `expect` you pass, such as `{"visible":true}` or `{"mailbox":"fern"}`, and fails after 30 s when it never holds. Call it without one for a plain read.
- A macOS notification banner, such as "See what's new in macOS Tahoe" on a fresh VM, covers the screen at a layer above the panel. Click it away before driving.
- attn types a capture only after 30 seconds of quiet in the agent's terminal. `wsctl input` to that agent restarts the wait.
- Working but wrong: "Saved for <mailbox>" means attn stored the message, not that the agent saw it, and the history's "Read" mark has the tooltip "Retrieved from the inbox; not necessarily understood or acted upon." The proof is the typed text on the agent's screen.
