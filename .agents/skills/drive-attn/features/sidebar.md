# Sidebar

The window's list of what the user works with, and the title bar above it. The sidebar's shape follows the profile's flow, and each shape collapses into a smaller one:

| Flow | Open | Collapsed |
| --- | --- | --- |
| Desktop | The desktop sidebar: crew, each desktop with its agents and tiles, empty desktops folded, the automations queue's desktops | The rail: a thin column with Home, a chip for each desktop, and one ⚡ chip for automations |
| Attention queue | The attention queue sidebar: Home, crew, role chips, the agents owed a turn, the agent list, automation runs, desktop chips | The attention queue bar in the title bar: a waiting pill, runs, desktop chips, the shelf |

- **People:**
  - Shape: `session.toggleSidebar`, the title bar's sidebar button, and the palette's "Hide the sidebar" collapse and expand it.
  - Agent list: `sidebar.agentList` opens and closes the list of agents owed no turn in the attention queue sidebar.
    - Typing filters by name, seed id or seed slug. Escape clears the filter, then closes the list.
    - A role heading folds its section. Role chips stand above the waiting agents when they have two or more roles. Any number can be on, and they choose which roles the waiting agents and the list show. With none on, or with All, every role shows. A chip's count stays the total of its role.
  - Row: a press opens it. Its buttons show on hover. The actions menu has priority, rename, reload and close, a move to a desktop for an agent in a tile, and phone notifications with a paired phone. The chief and crew members have "Ask … to close". A bot's session has no close. The popover of a delegation or a pull request highlights the rows of its agents.
  - Width: drag the right edge, or double-click it for the default. Escape cancels a drag. `sidebar.wider` and `sidebar.narrower`, their palette commands and "Reset sidebar width" step it. **Settings → Appearance** and `attn settings set sidebar_width` set it.
  - Desktops: drag a desktop's row to reorder. [desktops.md](desktops.md) covers the rest.
  - Title bar: New, Commands, the flow switch, the sidebar button and notifications on the left. The shelf or the attention queue bar is in the middle. The garden, notebook, ledger, automations, asks and machines, the instance marker and the profile pill are on the right. Each opens the feature of its name.
- **Agents:** `attn session rename` sets the name that a row shows, and `attn callout` can point at the sidebar and at some of the title bar's buttons ([callouts.md](callouts.md)).

## Differs

- **Restart:** the width is a setting of the daemon. Folded roles, chosen role chips and the browser tiles whose tabs are folded ([browser.md](browser.md)) are kept by the app on this machine. The app starts with the sidebar expanded and the agent list closed.
- **Width:** both open sidebars share it. It goes from 200 to 600, and stops earlier in a narrow window, so that tiles keep 480.
- **Outposts:** an agent on an offline outpost keeps its row, marked offline, and is left out of the waiting count.
- **Profiles:** the sidebar shows one profile's desktops, agents and crew. All profiles share one flow.
- **Harnesses:** a row shows its harness's logo. With `sidebar_harness_logos_enabled` off, a row still names its harness on hover.
- **Settings:** with `surfaces_enabled` and `modules_enabled` on, the desktop sidebar has the Home desktop's line in place of its Home button ([home.md](home.md)). With `modules_enabled` on, a module can draw the attention queue sidebar ([modules.md](modules.md)). While bots are on, both flows have a Bots section ([bots.md](bots.md)).
- **Keyboard:** on macOS a focused text field keeps `session.toggleSidebar`. The width keys go by the key's place on the keyboard, not its letter. ↑ and ↓ walk the rows of the attention queue sidebar. In the desktop sidebar, Tab walks the rows and their buttons, and Space presses one, once the keyboard is out of a terminal.
- **Accessibility:** in the attention queue sidebar, the list keeps the focus and names the row it reached as its active descendant.
- **Idle cost:** the app wakes for a turn's age only when the text changes. A settling bar animates only while it counts down.

## Traps

- The agent list's filter takes the keyboard when the list opens, so `session.prev` and `session.next` do nothing until Escape or a press moves the focus. On macOS neither does `session.toggleSidebar`.
- `sidebar.agentList` opens the palette's agent list in desktop flow, on the attention queue bar, while an agent's tile fills the window, and beside a module's sidebar that exports no `action`. That is meant.
- While the sidebar is collapsed, the width keys change nothing and say so in a notice. "Reset sidebar width" still works.
- The title bar has no Home button. Go home with `session.goToDashboard`, the rail or the sidebar.
- The bell reads "Show Notifications" and the palette "Show notifications". Both are the same command.
