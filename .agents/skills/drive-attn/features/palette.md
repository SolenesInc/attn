# Palette

Search and run commands, agents and tiles from the keyboard, like the VS Code command palette. It has two lists. The agent list holds the chief and crew, the agents owed a turn in queue order, the other agents, then tiles. The command list holds everything attn can do, with its shortcut, and learns which commands the user picks.

- **People:**
  - `ui.actionMenu` opens the agent list. Enter goes to the highlighted row, or starts a session for a crew member that is between sessions. So do the attention queue bar's waiting pill, and `sidebar.agentList` wherever the attention queue sidebar is not showing.
  - `ui.commandPalette` opens the command list. So do `>` typed in the agent list, and the title bar's Commands button.
  - `session.settle`, `session.priority` and `session.snooze` act on the highlighted agent.
  - `file.open` opens another finder, not this palette ([markdown.md](markdown.md), [notebook.md](notebook.md)).
- **Agents:** None. The rows show people what agents do: the status (`chief`, `waiting`, `approval`, `working`, `idle`, `snoozed` or `between sessions`), turn age, desktop number, priority, and the icon of a delegation role. The head of the queue also shows the key of `session.jumpToWaiting`. A crew member between sessions has a row of its own, `palette.row.member:<member>`, which names its launch desktop. `attn callout` can point at the Commands button ([callouts.md](callouts.md)).

## Differs

- **Commands about the agent on screen:** settle, reload, rename, priority, delegation chain, pull requests, seeds, stake, usage, context cap, open in editor, fork actions, snooze and unsnooze. Each shows only when it applies.
- **Order of commands:** how well the words match, then the commands about the agent on screen, then how often and how lately the user picked each in this profile. A pick's weight halves every 14 days. The daemon keeps it by command id, so a renamed id starts over.
- **Flow:** snooze and unsnooze work only in attention queue flow. Settle works there on an agent owed a turn, and in either flow on an agent of the automations queue. Priority works in both.
- **Profiles:** the lists and what the palette learned belong to one profile. A profile switch picked here counts in the profile it was picked in.
- **Harnesses:** the context cap command is for Claude Code and Codex. Shared Codex adds commands of its own ([shared-codex.md](shared-codex.md)).
- **Settings:** the titled commands of the profile's modules need `tile_calls_enabled` ([modules.md](modules.md)). "Route <name>'s delegations…" needs `delegation_routing_enabled`, `repository_resolver_enabled` and an outpost ([machines.md](machines.md)). Escape goes back from its rows to the commands.
- **Keyboard:** Escape closes the palette and gives the focus back to where it was.
- **Idle cost:** the palette exists only while it is open, and asks the daemon for its history once each time it opens.
- **Accessibility:** the field keeps the keyboard and names the highlighted row as its active descendant, so VoiceOver reads "Set up Chief (2 of 19)".

## Traps

- The open list keeps its order. A pick shows its effect the next time the palette opens.
- It learns only from picks in the command list, never from a shortcut, an agent or a tile.
- An id matches from its start, with at least 4 characters. The middle of an id finds nothing.
- Every typed word must match a command's title, description or keywords. `queue` or `new` match several, so type the whole title and check the highlighted row before Enter.
- While the list reads "Loading command history…", wait for a command's row.
- A missing command is usually conditional: it needs an agent on screen, an agent owed a turn, attention queue flow, or its feature. The toggle of an experimental feature shows only for a search that names it.
- The keys that open the palette do nothing while another dialog, Settings, the ledger, the fullscreen garden or notebook, or a snooze menu is open.
- Settle, snooze and priority in the palette need a shortcut of one key press. The footer says so when settle or snooze is bound to a sequence.
