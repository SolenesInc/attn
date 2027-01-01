# Sidebar

The sidebar lists your agents and desktops, and in desktop flow your tiles too, so that you can go to any of them. The title bar sits above it, with buttons for attn's other views. The sidebar's shape follows the flow, and each shape collapses into a smaller form:

| Flow | Open | Collapsed |
| --- | --- | --- |
| Desktop | The desktop sidebar: crew, each desktop with its agents and tiles (empty desktops folded), and the automations queue's desktops | The rail: a thin column with Home, a chip for each desktop, and one ⚡ chip for automations |
| Attention queue | The attention queue sidebar: Home, crew, role chips, agents owed an attention turn, the agent list, automation runs, and desktop chips | The attention queue bar in the title bar: a waiting pill, automation runs, desktop chips, and the shelf |

- **People:**
  - **Collapse and expand:** `session.toggleSidebar`, the title bar's sidebar button, and the palette command "Hide the sidebar" collapse and expand the sidebar.
  - **Agent list:** `sidebar.agentList` opens and closes the list of agents owed no attention turn in the attention queue sidebar. While `queue_v2_enabled` is on, the action has no default shortcut: the row below the waiting agents and a shortcut that the user sets still open the list.
    - Typing filters the list by name, seed id, or seed slug. Pressing Escape clears the filter first, then closes the list.
    - Clicking a role heading folds its section.
    - Role chips appear above the waiting agents when the sidebar's agents span two or more roles. You can turn on any number of chips to choose which roles appear among the waiting agents and in the agent list. With no chips on, or with All on, every role shows. Each chip's count stays the total for its role.
  - **Agents under the one that started them:** while `queue_v2_enabled` is on, "Fold" and "Expand" above the waiting agents, or the module command `queue.fold`, set `queue.fold` for the profile. An agent that does not wait is a thin line (`queue-above.<session>`). Several in a row, each the only one under the last, share the line of the last one with "+N". Pressing it, Enter on it, or the module command `queue.run` opens or closes them in this window until the app restarts. In desktop flow the sidebar keeps its order and indents an agent only right under the one that started it.
  - **Rows:** pressing a row opens that item. A row's buttons appear on hover, except the × on the tab a browser tile shows, which stays in view ([browser.md](browser.md)).
    - The row's actions menu includes priority, rename, reload, and close, along with moving an agent in a tile to a desktop, and phone notifications when a phone is paired. For the chief and crew members, the close item reads "Ask … to close". A bot's session has no close item.
    - Opening the popover for a delegation or a pull request highlights the rows of its agents.
  - **Width:** drag the right edge to resize the sidebar, double-click the edge to restore the default width, or press Escape to cancel a drag. `sidebar.wider`, `sidebar.narrower`, and their palette commands step the width, while "Reset sidebar width" restores the default. **Settings → Appearance** and `attn settings set sidebar_width` set the width directly.
  - **Reordering desktops:** drag a desktop's row to reorder desktops ([desktops.md](desktops.md) covers the rest).
  - **Title bar:** the left side holds New, Commands, the flow switch, the sidebar button, and notifications. The middle holds either the shelf or the attention queue bar. The right side holds the garden, notebook, ledger, automations, asks, machines, the instance marker, and the profile pill. Each opens the feature of its name.
- **Agents:** `attn session rename` sets the name that a row shows, and `attn callout` can point at the sidebar and at some of the title bar's buttons ([callouts.md](callouts.md)).

## Differs

- **Restart:** the daemon stores the sidebar width as a setting, while the app keeps folded roles, chosen role chips, and browser tiles whose tabs are folded ([browser.md](browser.md)) on this machine. The app starts with the sidebar expanded and the agent list closed.
- **Width:** the desktop sidebar and the attention queue sidebar share one width. The width runs from 200 to 600 pixels, and a narrow window stops it earlier so that tiles keep 480 pixels.
- **Outposts:** an agent on an offline outpost keeps its row with an offline mark, and attn leaves that agent out of the waiting count.
- **Profiles:** the sidebar shows one profile's desktops, agents, and crew. All profiles share one flow.
- **Harnesses:** each row shows its harness's logo. When `sidebar_harness_logos_enabled` is off, hovering over a row still names its harness.
- **Settings:** the desktop sidebar shows the Home desktop's line in place of a separate Home button ([home.md](home.md)). A module can draw the attention queue sidebar ([modules.md](modules.md)). While bots are on, both flows have a Bots section ([bots.md](bots.md)).
- **Keyboard:** on macOS, a focused text field keeps `session.toggleSidebar` instead of toggling the sidebar. The width shortcuts match each key's physical place on the keyboard, not its letter. In the attention queue sidebar, ↑ and ↓ walk the rows. In the desktop sidebar, once keyboard focus is out of a terminal, Tab walks the rows and their buttons, and Space presses the focused item.
- **Accessibility:** in the attention queue sidebar, the list keeps focus and names the row it reached as its active descendant. A desktop chip tells about an open ask only in its accessible name, and shows no mark for that ask on screen.
- **Idle cost:** the app wakes to update a turn's age only when the text changes. A settling bar animates only while it counts down.

## Traps

- Opening the agent list puts keyboard focus in its filter field, so `session.prev` and `session.next` do nothing until Escape or a press moves focus elsewhere. On macOS, `session.toggleSidebar` also does nothing while that field has focus.
- `sidebar.agentList` opens the palette's agent list instead of the sidebar's list in four cases: in desktop flow, on the attention queue bar, while an agent's tile fills the window, and beside a module's sidebar that exports no `action`. That behavior is intentional.
- While the sidebar is collapsed, the width shortcuts change nothing and show a notice saying so. "Reset sidebar width" still works.
- Known fault: only the left half of the sidebar's edge can be dragged where Home or a tile draws over the right half, so `drag sidebar.resize`, which starts in the middle, may do nothing. Start the drag with `"at": [0.25, 0.5]`.
- The title bar has no Home button. Go home with `session.goToDashboard`, the rail, or the sidebar.
- The notifications bell reads "Show Notifications" and the palette reads "Show notifications". Both run the same command.
