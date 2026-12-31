# Palette

The palette lets you search and run commands, or jump to agents and tiles, from the keyboard, like the VS Code command palette. The palette has two lists. The agent list holds the bots first while bots are on, then the chief and crew, then agents owed an attention turn in queue order, then all other agents, and finally tiles. A search lists each tab of a browser tile on its own ([browser.md](browser.md)). The command list holds everything attn can do, along with each command's shortcut, and learns which commands the user picks.

- **People:**
  - `ui.actionMenu` opens the agent list, as do the waiting pill in the attention queue bar and `sidebar.agentList` whenever the attention queue sidebar is not showing. Pressing Enter jumps to the highlighted row, or starts a session if that row is a crew member between sessions.
  - `ui.commandPalette` opens the command list. Typing `>` in the agent list or clicking the title bar's Commands button also opens the command list.
  - While the agent list is open, `session.settle`, `session.priority`, and `session.snooze` act on the highlighted agent.
  - `file.open` opens a separate finder, not this palette ([markdown.md](markdown.md), [notebook.md](notebook.md)).
  - Agent rows show people what each agent is doing: its status (`chief`, `waiting`, `approval`, `working`, `idle`, `snoozed`, or `between sessions`), turn age, desktop number, priority, and the icon of its delegation role.
  - The agent at the head of the attention queue also shows the key for `session.jumpToWaiting`.
  - Each crew member between sessions has its own row, `palette.row.member:<member>`, which names the member's launch desktop.
- **Agents:** none, except that `attn callout` can point at the Commands button ([callouts.md](callouts.md)).

## Differs

- **Commands about the agent on screen:** the command list offers settle, reload, rename, priority, delegation chain, pull requests, seeds, stake, usage, context cap, open in editor, fork actions, snooze, and unsnooze. Each command appears only when it applies.
- **Order of commands:** commands sort first by how well they match the typed words, next by whether they act on the agent on screen, and then by how often and how recently the user picked each command in this profile. Each pick's weight halves every 14 days. Because the daemon stores pick history by command id, renaming a command id starts its history over.
- **Flow:** snooze and unsnooze work only in attention queue flow. Settle works in attention queue flow on an agent owed an attention turn, and in either flow on an agent in the automations queue. Priority works in both flows.
- **Profiles:** both lists and the palette's learned command history belong to one profile. Picking a profile switch from the palette counts in the profile where the user picked it.
- **Harnesses:** the context cap command applies only to Claude Code and Codex. Shared Codex adds commands of its own ([shared-codex.md](shared-codex.md)).
- **Settings:** commands from the profile's modules, and the questions that some of them ask in the palette, need `modules_enabled` ([modules.md](modules.md)). "Route <name>'s delegations…" needs an outpost ([machines.md](machines.md)). Pressing Escape inside that command's rows returns to the command list.
- **Restart browser:** the command list offers it only on macOS, while Chromium runs and `browser_restart_enabled` is on. The tabs of the profile on screen load again with their sign-ins and stored data. Text typed in a page is lost, and running downloads are cancelled. When Chromium's network process, which all profiles share, does not answer, attn ends it, so other profiles' running requests and downloads fail too, and a sign-in from the last seconds can be lost.
- **Keyboard:** pressing Escape closes the palette and returns focus to where it was before.
- **Idle cost:** the palette exists only while open, and asks the daemon for command history once each time it opens.
- **Accessibility:** the search field keeps keyboard focus and names the highlighted row as its active descendant, so VoiceOver reads rows like "Set up Chief (2 of 19)".

## Traps

- An open list keeps its order. A pick shows its effect the next time the palette opens.
- The palette learns only from picks in the command list, never from a shortcut, an agent, or a tile.
- Searching by an id matches only from the start of the id and needs at least 4 characters. The middle of an id finds nothing.
- Every typed word must match a command's title, description, or keywords. Words like `queue` or `new` match several commands, so type the full title and check the highlighted row before pressing Enter.
- While the list reads "Loading command history…", wait for the command's row to appear.
- A missing command is usually conditional: it needs an agent on screen, an agent owed an attention turn, attention queue flow, or its feature. An experimental feature's toggle shows only when the search names that feature.
- The shortcuts that open the palette do nothing while another dialog, Settings, the ledger, the fullscreen garden, the fullscreen notebook, or a snooze menu is open.
- Using settle, snooze, or priority inside the palette requires a shortcut of one key press. When settle or snooze is bound to a sequence, the footer says so.

## By hand

- **Restart browser:** in a macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)) with Chromium tiles, sign in to a page with a session cookie, and store something in it. In a second profile, type in a page with `attn browser`, which keeps that page loaded. Restart the first profile's browser: its tabs come back signed in with what they stored, and the second profile's page still holds the typed text. Then stop the instance's own network process (a child of its app with `--utility-sub-type=network.mojom.NetworkService`) with `kill -STOP`, and restart again: pages load.
