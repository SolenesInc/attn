# Quick capture

Quick Capture lets you send a message, with files, to the chief or a crew member without leaving the app you are in. On macOS, a global shortcut opens a small panel over that app. You write your message, press Enter, and return to where you were. A program you pair with attn (a paired sender) sends the same kind of message to any live agent with `attn send`, and a module's screen does so with `agent.message`, on your own click or key. In each case, attn puts the message in the agent's conversation as your own words.

- **People:**
  - **The panel (macOS):** the global shortcut and **File → Quick Capture** in the menu bar open the panel, where you write a message, choose the recipient, attach files, and send. **Recent** in the panel lists the messages sent to the chief or a crew member. No palette command opens the panel.
  - **The global shortcut (macOS):** running "Customize keyboard shortcuts" in the palette opens the shortcut editor, where you can change, reset, or turn off the shortcut in the "Quick Capture · system-wide" section ([shortcuts.md](shortcuts.md)). The setting `capture.shortcut` holds the shortcut, and an empty value turns the shortcut off.
  - **Pairing a program:** when a program asks to pair, a dialog in the app shows the program's name and a code, with Deny and Allow buttons.
  - **Paired senders:** **Settings → Clients** lists your paired senders and lets you revoke one or all of them. The same page also lists MCP clients ([external-mcp.md](external-mcp.md)).
  - **From a program or your own shell:** `attn send pair` asks to pair and prints a token. `attn send <session>` sends a message and files, and `attn send sessions` lists the agents a paired sender can reach. `attn send senders` and `attn send unpair` manage paired senders. A paired sender can also call a model ([model-calls.md](model-calls.md)).
  - **From a module's screen:** your own click or key on a screen you see can run `agent.message`. The message's first line names the module instead of Quick Capture (`agent-message` in [modules.md](modules.md)).
  - **Where the message appears:** the message shows in the agent's conversation, in its terminal or its chat, as text that you entered.
- **Agents:** an agent receives Quick Capture messages and never sends them. For each attached file, the message includes an `attn agent attachment` command that the agent runs to save the file. At the start of each session, the chief and crew members read how to treat a Quick Capture message.
- **Triggers:** when you send a message from the panel to the chief or a crew member who is between sessions, attn starts a session for that member.

## Differs

- **Linux:** the panel, the global shortcut, and the **File → Quick Capture** menu item exist only on macOS. Pairing, `attn send`, **Settings → Clients**, and `attn agent attachment` work on both macOS and Linux.
- **The panel and `attn send`:** the panel sends to the chief or a crew member and reaches that member in whatever session they have. In contrast, `attn send` takes a session id rather than a session name, and refuses a closed session. **Recent** lists every message sent to the chief or a crew member, from the panel or from another client, and none sent to a session with `attn send` or from a module's screen.
- **Profiles:** the panel's list of recipients, its draft, and **Recent** belong to the profile the app shows. A paired sender belongs to the profile the app showed when you allowed the pairing. In a shell outside attn, `attn send senders`, `attn send unpair`, and `attn agent attachment` need `--profile` when more than one profile exists.
- **Outposts:** `attn send` reaches agents on an outpost by session id. Attached files stay on the home, and `attn agent attachment` brings them to the machine where the agent runs.
- **Harnesses:** in every harness, a Quick Capture message counts as your own words, including any approval the message contains. Claude Code receives the message through its mod. Chats, shared Codex, OpenCode, and plugin harnesses that take messages receive it through a channel of their own. When attn has to type the message into a terminal instead, attn waits until you have typed nothing in that terminal for 30 seconds ([inbox.md](inbox.md)).
- **Flow:** a Quick Capture message counts as your prompt rather than a notification, so the agent opens an attention turn when that agent stops. Even so, a crew member, including the chief, stays in the Crew section of the sidebar unless `queue_crew_enabled` is on.
- **Restart:** the daemon keeps one draft for each profile, holding the draft's text, recipient, and files. Because the panel writes each change to disk locally first, a draft also survives a lost connection and an app restart. If a quit or a lost connection cuts off a send, the panel shows "Submission unconfirmed" and asks the daemon whether the message was saved before the panel can send again. A pairing request waits through an app restart, but ends when the daemon stops.
- **Keyboard in the panel:** Escape closes the list of recipients first, then **Recent**, and finally the panel. Enter sends the message, and Shift+Enter starts a new line. ⌘K opens the list of recipients, and ⌘1 to ⌘4 choose one of the first four recipients, with the chief first. ⌘W hides the panel, and the app's text-size shortcuts work in the panel too.
- **Accessibility:** while the list of recipients is open, the message field keeps keyboard focus and names the highlighted recipient as its active descendant. The "To" button is not in the Tab order, because ⌘K opens the list. Removing a file moves focus to the message field, and opening **Recent** moves focus to "Back to draft".

## Traps

- A named instance starts without a global shortcut because only production has a default. Set `capture.shortcut` before you try to open the panel. Using "Reset" in the shortcut editor sets production's default shortcut, which any production attn running on the same Mac already holds.
- `attn settings set capture.shortcut` accepts any text, including on Linux. On macOS, the app then refuses any shortcut that lacks ⌘, Control, or Option, or any shortcut that macOS or another app holds. After a refusal, the app keeps the previous shortcut and shows the reason in the shortcut editor.
- In **Recent**, "Read" means that attn placed the message in the agent's conversation, not that the agent understood or acted on the message. "Sent" and "Saved for <name>" mean that attn stored the message. "Read" can go back to "Sent" when Claude Code's mod returns the message. Look for the message on the agent's screen as proof.
- After each send, the panel switches the recipient back to the chief.
- Until the upload finishes, the panel reads a dropped or pasted file from its original location. If the file moves before the upload finishes, the panel cannot send it.
- A paired sender's last-used time updates at most once a minute. **Settings → Clients** reads that time when the page opens, so switch to another section and back to see an updated time.
- When attn types a Quick Capture message into a terminal whose prompt holds text you left unsent for more than 30 seconds, the message goes after that text, and both go out as one prompt.
- On a fresh VM, a macOS notification banner can cover the panel. Close the banner before you drive the panel.

## By hand

Every check of the panel needs macOS, keyboard focus, and system input. Because a shared Mac forbids taking focus and system input, use a macOS VM that you have to yourself ([macOS VM](../../../../docs/internal/macos-vm.md)). The `native-quick-capture` scenario drives most of these steps and also runs only on a display that the scenario owns.

**Tools for system input.** Because `bridge` reaches only the app's own windows, these steps need three things:

- **The panel's own automation:** `bridge --capture` drives the panel, which `scripts/vm drive` does not reach. `bridge --capture state '{"of":"capture"}'` reads what the panel holds, and `bridge --capture run '{"name":"dismiss"}'` hides the panel. In the main window, `bridge state '{"of":"capture-shortcut"}'` reads the shortcut the app holds and the reason for any refusal.
- **System-wide input:** the input driver sends system-wide keys that reach the global shortcut. Build the input driver in the VM, where it has the Accessibility permission, with `swiftc app/scripts/real-app-harness/InputDriver.swift -o input_driver`. Use `global_key --key b --modifiers control,option` to press keys, `global_text --text "…"` to type, `menu --bundle-id <app> --path "File>Quick Capture"` to use the menu bar, and `frontmost` to print the app in front. While no shortcut is set, a global key goes to the app in front, such as your terminal.
- **Another app in front:** the panel must open over another app. To test dropping a file, that other app must also offer files to drag, as the scenario's fixture app does. To click inside the panel while leaving the other app in front, use the input driver's `--bundle-id <app> click --no-activate --window-title "Quick Capture" --relative-x <x> --relative-y <y>`.

**The steps:**

- **Shortcut:** set `capture.shortcut` to `Control+Alt+KeyB` from the shell, then change the shortcut and turn it off in the shortcut editor. The shortcut editor records physical keys, which `bridge key` does not send. After each change, `capture-shortcut` and `attn settings get capture.shortcut` agree. When you try `Shift+KeyB`, `capture-shortcut` gives a reason and keeps the previous shortcut.
- **Open and hide:** with another app in front, press the global shortcut. The panel appears with focus in the message field, and `frontmost` still prints the other app. When you press Escape, the panel hides and the other app has keyboard focus. The **File → Quick Capture** menu item opens the same panel, but makes attn the active app.
- **Write and send:** type a message, choose a crew member with ⌘2 and again through ⌘K, paste an image, and drop a file. The panel's state counts both files. After you press Enter, the panel hides, the agent's screen shows the message, and the agent can save both files. Open the panel again: its draft is empty, and **Recent** lists the message.
- **A crew member between sessions:** send a message to a crew member that `attn crew list` shows as between sessions. attn starts a session for that member, and the session's screen shows the message. To check this without the panel, including on Linux, send `quick_capture_send` with a mailbox of kind `crew_member` from a client of your own, as [inbox.md](inbox.md) describes under "A quick capture without the app".
- **Draft:** write text, paste an image, hide the panel, and restart the app. The panel shows the same text and image again. Because the app starts the daemon again if you stop it, this step cannot show a draft written without a connection.
- **An agent on an outpost:** this step needs an outpost, set up as [outposts.md](outposts.md) describes, and does not need a Mac. Send a file with `attn send` to a session on the outpost. Running `attn agent attachment` from that agent saves the file on the outpost.
