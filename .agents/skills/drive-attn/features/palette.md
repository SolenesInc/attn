# Palette

The palette lets you search and run commands, or jump to agents and tiles, from the keyboard, like the VS Code command palette. The palette has two lists. The agent list holds the bots first while bots are on, then the chief and crew, then agents owed an attention turn in queue order, then all other agents, and then tiles. While `conversation_search_enabled` is on, a search also shows the conversations that said the typed words, below the tiles. A search lists each tab of a browser tile on its own ([browser.md](browser.md)). The command list holds everything attn can do, along with each command's shortcut, and learns which commands the user picks.

- **People:**
  - `ui.actionMenu` opens the agent list, as do the waiting pill in the attention queue bar and `sidebar.agentList` whenever the attention queue sidebar is not showing. Pressing Enter jumps to the highlighted row, or starts a session if that row is a crew member between sessions.
  - `ui.commandPalette` opens the command list. Typing `>` in the agent list or clicking the title bar's Commands button also opens the command list.
  - While the agent list is open, `session.settle`, `session.priority`, and `session.snooze` act on the highlighted agent.
  - While `conversation_search_enabled` is on, typing at least 2 characters of search words in the agent list shows a "Said in conversations" group below the agents and tiles ([ledger.md](ledger.md)). The group holds the best 3 matching conversations (`palette.row.said:<session>`), closed ones included, and a last row (`palette.row.said-all`) that opens Sessions with the same search. Pressing Enter on a conversation opens it in Sessions at its best match without starting or resuming the agent. Pressing Enter on `palette.row.said-all` opens Sessions with the search, also before results arrive.
  - `file.open` opens a separate finder, not this palette ([markdown.md](markdown.md), [notebook.md](notebook.md)).
  - Agent rows show people what each agent is doing: its status (`chief`, `waiting`, `approval`, `working`, `idle`, `snoozed`, or `between sessions`), turn age, desktop number, priority, and the icon of its delegation role.
  - The agent at the head of the attention queue also shows the key for `session.jumpToWaiting`.
  - Each crew member between sessions has its own row, `palette.row.member:<member>`, which names the member's launch desktop.
- **Agents:** none, except that `attn callout` can point at the Commands button ([callouts.md](callouts.md)).

## Differs

- **Commands about the agent on screen:** the command list offers settle, reload, rename, priority, agent chain, pull requests, seeds, stake, usage, context cap, open in editor, fork actions, snooze, and unsnooze. Each command appears only when it applies.
- **Order of commands:** commands sort first by how well they match the typed words, next by whether they act on the agent on screen, and then by how often and how recently the user picked each command in this profile. Each pick's weight halves every 14 days. Because the daemon stores pick history by command id, renaming a command id starts its history over.
- **Flow:** snooze and unsnooze work only in attention queue flow. Settle works in attention queue flow on an agent owed an attention turn, and in either flow on an agent in the automations queue. Priority works in both flows.
- **Profiles:** both lists, conversation search, and the palette's learned command history belong to one profile. Picking a profile switch from the palette counts in the profile where the user picked it.
- **Queue v2** (`queue_v2_enabled`, in attention queue flow and in desktop flow): each agent row leads with its role icon, and the list shows the highlighted agent's chain (`palette.chain.<session>`), one agent per line. Search also matches an agent's role and the names of the agents above it. In the attention queue bar, the list opens under the waiting pill. Hovering over the pill shows the same list. If the highlighted agent leaves the list, the highlight clears, so Enter and the settle key do nothing until the user moves.
- **Harnesses:** the context cap command applies only to Claude Code and Codex. Shared Codex adds commands of its own ([shared-codex.md](shared-codex.md)).
- **Settings:** "Route <name>'s delegations…" needs an outpost ([machines.md](machines.md)). Pressing Escape inside that command's rows returns to the command list.
- **Conversation search:** runs only in the agent list while `conversation_search_enabled` is on, never while the setting is off and never in the command list (`>`), snooze, move to desktop, route, or a module's question. It uses the same pause, slow indicator, and message-query rules as Sessions ([ledger.md](ledger.md)), including dates (`today`, `yesterday`, `7d`, `30d`, `from:`, `to:`) and `dir:`. `palette.row.said-all` reads "See all N conversations" once the current search finds more than 3, and "Search conversations for “words”" otherwise. The list keeps room for three of the tallest rows while it waits. Results that arrive never move the highlight or shift `palette.row.said-all`: until the user presses ↑ or ↓ or moves the pointer over a row, the highlight rests on the first agent or tile that matches, or on `palette.row.said-all` when none matches. When a newer answer drops the highlighted conversation, the highlight moves to `palette.row.said-all`.
- **Restart browser:** the command list offers it only on macOS, while Chromium runs and `browser_restart_enabled` is on. The tabs of the profile on screen load again with their sign-ins and stored data. Text typed in a page is lost, and running downloads are cancelled. When Chromium's network process, which all profiles share, does not answer, attn ends it, so other profiles' running requests and downloads fail too, and a sign-in from the last seconds can be lost.
- **Keyboard:** pressing Escape closes the palette, ends any active conversation search, and returns focus to where it was before.
- **Idle cost:** the palette exists only while open, asks the daemon for command history once each time it opens, and stops its conversation search on close.
- **Accessibility:** the search field keeps keyboard focus and names the highlighted row as its active descendant, so VoiceOver reads rows like "Set up Chief (2 of 19)".

## Traps

- An open list keeps its order. A pick shows its effect the next time the palette opens.
- The palette learns only from picks in the command list, never from a shortcut, an agent, or a tile.
- Searching by an id matches only from the start of the id and needs at least 4 characters. The middle of an id finds nothing.
- Every typed word must match a command's title, description, or keywords. Words like `queue` or `new` match several commands, so type the full title and check the highlighted row before pressing Enter.
- While the list reads "Loading command history…", wait for the command's row to appear.
- A missing command is usually conditional: it needs an agent on screen, an agent owed an attention turn, attention queue flow, or its feature. An experimental feature's toggle shows only when the search names that feature.
- The shortcuts that open the palette do nothing while another dialog, Settings, the fullscreen garden, the fullscreen notebook, or a snooze menu is open. Over the ledger they open the palette in its place, and a search left in Sessions does not carry over.
- Using settle, snooze, or priority inside the palette requires a shortcut of one key press. When settle or snooze is bound to a sequence, the footer says so.
- While `conversation_search_enabled` is on, an agent found by name can also appear under "Said in conversations". `palette.count` counts agents and tiles only, never conversations or `palette.row.said-all`.
- Date tokens (`today`, `yesterday`, `7d`, `30d`, `from:`, `to:`) and `dir:` narrow conversation search in the agent list, but still count as plain words against agent and tile names. A query with only filters and fewer than 2 characters of search words starts no conversation search. `repo:` and `profile:` do not filter results inside the palette, though opening Sessions passes the full query on to Sessions.
- Pressing Enter right after typing never picks a conversation row, even when no agent or tile matches. Move to a conversation row with ↑ or ↓, or the pointer, first.
- `session.settle`, `session.priority`, and `session.snooze` act only on agent rows, never on rows under "Said in conversations".

## By hand

- **Restart browser:** in a macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)) with Chromium tiles, sign in to a page with a session cookie, and store something in it. In a second profile, type in a page with `attn browser`, which keeps that page loaded. Restart the first profile's browser: its tabs come back signed in with what they stored, and the second profile's page still holds the typed text. Then stop the instance's own network process (a child of its app with `--utility-sub-type=network.mojom.NetworkService`) with `kill -STOP`, and restart again: pages load.
