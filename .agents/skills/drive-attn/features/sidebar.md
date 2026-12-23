# Sidebar

The sidebar is the window's list of what the user works with. Its shape depends
on the profile's flow. In desktop flow, the desktop sidebar shows each desktop
with its agents and tiles, and collapses to a thin column of desktop chips. In
attention queue flow, the attention queue sidebar shows Home, the crew, the
agents owed a turn, the rest of the agents, automation runs, and desktop chips,
and collapses to the attention queue bar across the top. The title bar holds New,
Commands, the flow switch, the sidebar toggle, notifications, the shelf or
attention queue bar, tool buttons, and the profile pill. The sidebar has no header.

## Sub-features

- `desktop-sidebar`: desktop flow's sidebar showing crew pills, active and current desktops, folded empty desktop pills, and automations-queue desktops.
- `collapsed-rail`: the desktop sidebar collapsed to a thin column with Home, user desktop chips, and a single ⚡ Automations chip when needed.
- `queue-sidebar`: attention queue flow's sidebar with Home, crew pills, the waiting well, agent list, flat automation runs, and desktop chips.
- `queue-bar`: the attention queue sidebar collapsed into the title bar as a waiting pill with peek, runs, desktop chips, and the shelf ([desktops.md](desktops.md)).
- `agent-list`: list of the profile's agents below the waiting well, filterable by name, seed id or seed slug, grouped into collapsible role sections whose folded state persists across restarts.
- `role-chips`: multi-select role filter chips above the waiting well that scope the waiting list and sections and persist across restarts.
- `collapse`: collapse the sidebar down to the rail or attention queue bar, and expand it again.
- `title-bar`: the window toolbar holding New, Commands, flow switch, sidebar toggle, notifications, shelf or attention queue bar, tool buttons, machines, instance marker, and profile pill.
- `resize`: drag the open sidebar's right edge to resize it, or double-click the edge to reset to default width.
- `width-steps`: step the open sidebar width wider or narrower in 40px increments between 200px and 600px (or window width minus 480px) via keyboard or palette.
- `width-setting`: configure or reset the 240px default sidebar width in Settings → Appearance or via `sidebar_width`.
- `session-rows`: per-agent rows with state, harness mark, hover peek, full-name tooltip, actions menu, and delegation or PR popover highlighting ([desktops.md](desktops.md), [delegation.md](delegation.md)).

## How to get to it

### People

- Keys (`native/crates/attn-app/src/keymap.rs`): ⌘B (`session.toggleSidebar`) collapses and expands; ⌘⇧A (`sidebar.agentList`) toggles the agent list when the attention queue sidebar is visible and opens the agent palette otherwise (`native/crates/attn-app/src/sidebar/mod.rs`); a module screen drawing that sidebar takes the action only if it exports `action`, as the Sessions module does (`screen-place-actions` in [modules.md](modules.md)); ⌥⌘] (`sidebar.wider`) and ⌥⌘[ (`sidebar.narrower`) step width on physical keys ([shortcuts.md](shortcuts.md)).
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `toggle-sidebar` ("Hide the sidebar" / "Show the sidebar"), `sidebar-wider` ("Widen the sidebar"), `sidebar-narrower` ("Narrow the sidebar"), and `sidebar-reset-width` ("Reset sidebar width").
- Title bar (`native/crates/attn-app/src/shell.rs`, `native/crates/attn-app/src/title_bar.rs`):
  - `titlebar.left`: `titlebar.new` ("New agent"), `titlebar.commands` ("Commands"), `titlebar.flow`, `titlebar.sidebar` ("Collapse sidebar" / "Show sidebar"), and bell `titlebar.notifications` ("Show Notifications", `native/crates/attn-app/src/notifications/view.rs`).
  - `titlebar.middle`: the shelf, or the attention queue bar when collapsed in attention queue flow.
  - `titlebar.right`: `titlebar.garden` ("Show the garden"), `titlebar.notebook`, `titlebar.ledger`, `titlebar.automations`, `titlebar.asks` (`native/crates/attn-app/src/asks/view.rs`), `titlebar.machines` (when machine health is on), instance marker, and `titlebar.profile` (`native/crates/attn-app/src/profile_switcher.rs`).
- Desktop sidebar & rail (`native/crates/attn-app/src/sidebar/mod.rs`, `native/crates/attn-app/src/sidebar/chips.rs`, `native/crates/attn-app/src/sidebar/reorder.rs`):
  - Sidebar: Crew pills (`sidebar.crew.<member>`, `chief-slot`), draggable desktop groups `sidebar.desktop.<desktop>`, folded empty desktops `sidebar.empty_desktops`, session rows `sidebar.session.<session>` ("Open `<name>`") with `sidebar.session.<session>.actions`, and automations-queue desktops under `sidebar.automations.section` (finished rows under `sidebar.automations.finished`).
  - Bots section, in both flows, while bots are on: `sidebar.bots.add` and a row `sidebar.bot.<id>` per bot ([bots.md](bots.md)).
  - Rail (`rail`): `rail.home`, user desktop chips `rail.desktop.<number>`, and `rail.automations` (⚡) when automations-queue desktops exist.
- Attention queue sidebar & bar (`native/crates/attn-app/src/sidebar/queue_view.rs`, `native/crates/attn-app/src/sidebar/queue.rs`, `native/crates/attn-app/src/sidebar/bar_peek.rs`):
  - Sidebar: Crew pills (`sidebar.crew`), role chips `queue.chips` (`queue.chip.all`, `queue.chip.<section>`), waiting well `queue.waiting-well`, agent list toggle `queue.agents-toggle` with `queue.agents-counts`, "Filter agents" input (typing filters; Escape clears then closes), collapsible role headings `queue.role.<section>` (Crew, Orchestrators, Builders, Pathfinders, Prototypers, Other roles, Sessions), flat runs `queue.runs` (finished under `sidebar.automations.finished`), and desktop chips `queue.desktops` (`queue.desktop-overview`).
  - Bar: `titlebar.sidebar` expands it; waiting pill `queue-bar.pill` opens the agent palette on click and shows `queue-bar.peek` on hover.
- Resize & width (`native/crates/attn-app/src/sidebar/width.rs`, `native/crates/attn-app/src/settings/appearance.rs`): drag `sidebar.resize` (Escape cancels, double-click clears; `sidebar.width-label` shows width/limit); **Settings → Appearance** has "Sidebar width (pixels)" (`settings.setting.sidebar_width`) and "Use default" (`settings.sidebar-width.default`).
- Row actions menu (`native/crates/attn-app/src/sidebar/session_menu.rs`): "Mark priority", "Rename session", "Move to desktop…", "Reload session", and "Close session" ([queue-flow.md](queue-flow.md), [ledger.md](ledger.md), [crew.md](crew.md), [desktops.md](desktops.md), [agent-launch.md](agent-launch.md)).
- Driven in other files: ⌘↑ / ⌘↓ step desktops ([desktops.md](desktops.md)) or the attention queue ([queue-flow.md](queue-flow.md)); desktop switch/rename/close/drag ([desktops.md](desktops.md)); flow button ([queue-flow.md](queue-flow.md)); shortcut chips dock ([shortcuts.md](shortcuts.md)); harness logos ([harnesses.md](harnesses.md)); instance marker ([instances.md](instances.md)); delegation chain chips ([delegation.md](delegation.md)).
- Their own shell: `attn settings set sidebar_width <200-600>` moves the width live, and an empty value clears it.
- Where people see what agents do: state dots, harness marks, priority flags, turn ages, waiting counts, and waiting dots on desktop chips.

### Agents

None. Agents change what the sidebar shows without driving it: `attn session rename` sets the name a row shows ([ledger.md](ledger.md)), and `attn callout` can point at the `sidebar`, `home`, `commands`, `garden`, `desktops`, `queue`, `crew`, `asks`, and `settings-button` anchors ([callouts.md](callouts.md)).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"sidebar"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`. The app opens on home, and the baseline starts in desktop flow.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-sidebar.XXXX) && echo "export P=$P" >> $DRIVE_ENV` and an empty agent folder with `A=$(mktemp -d /tmp/drive-attn-sidebar-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`.
- Start two agents with `wsctl add-session --cwd $A --agent claude --label side-a --id side-a --place`, then the same with `side-b`. With no session the sidebar starts collapsed. The first agent expands it. Open `side-b` from its row and press `mod+alt+2` to send it to desktop 2. `bridge state '{"of":"desktops"}'` then lists two desktops: `<first desktop>` holding `side-a` and `<second desktop>` holding `side-b`.

- **Open an agent and a desktop from their rows.** `bridge wait '{"target":{"key":"sidebar.session.side-a"}}'` answers with the row "Open side-a". Run `bridge press` on it: `bridge state '{"of":"window"}'` shows `view: "Desktop"` and `on_screen: "side-a"`. Run `bridge press '{"target":{"key":"sidebar.desktop.<second desktop>"}}'`: that desktop is current in `bridge state '{"of":"profiles"}'`. Run `bridge press '{"target":{"key":"sidebar.home"}}'`: `view` is `Home`. With `surfaces_enabled` and `modules_enabled` on, the desktop sidebar has no `sidebar.home`. Press `sidebar.desktop.<profile>/home` instead, and the Home desktop is current ([home.md](home.md) `home-desktop`).
- **Collapse with the key and the title bar.** Press `bridge key '{"chord":"mod+b"}'` (`mod+alt+b` on Linux): `bridge wait '{"target":{"key":"rail"}}'` answers, with a `rail.desktop.<number>` chip for every desktop, and `sidebar_hidden` is true. Run `bridge press '{"target":{"key":"titlebar.sidebar"}}'`: the sidebar is back. Press it again: the rail again, and `mod+b` brings the sidebar back.
- **Collapse from the palette.** Press `mod+shift+k`, type `Hide the sidebar`, wait for `palette.row.command:toggle-sidebar` and press `Enter`: `rail` answers. Run the same command, now "Show the sidebar": `sidebar` is back.
- **The title bar's buttons.** Press `titlebar.commands`: `palette.dialog` answers. Press `Escape`. Press `titlebar.notifications`: `notifications.panel` answers. Press `notifications.close`: it goes. `titlebar.new`, the garden, notebook, ledger, automations and asks buttons and the profile pill open features of their own. To drive them, see [agent-launch.md](agent-launch.md), [garden.md](garden.md), [notebook.md](notebook.md), [ledger.md](ledger.md), [automations.md](automations.md), [asks.md](asks.md) and [profiles.md](profiles.md).
- **The attention queue sidebar and its agent list.** Run `./attn settings set queue_mode_enabled true`: `bridge wait '{"target":{"key":"sidebar.queue"}}'` answers, with `queue-turn.side-a` and `queue-turn.side-b`, which are owed a turn since they booted. Settle `side-b` with `bridge press '{"target":{"key":"queue-turn.side-b.settle"}}'` ([queue-flow.md](queue-flow.md)). Press `mod+shift+a` (`mod+alt+a` on Linux): `queue-settled.side-b` shows. Run `bridge type '{"text":"zzz"}'`: the filter took the keyboard when the list opened, so `queue-settled.side-b` goes and the list reads "Nobody else.". Press `Escape`: the filter clears. Press `Escape` again: the list closes. Press `mod+shift+a` (`mod+alt+a` on Linux) to open it again: `queue.role.sessions` reads "Sessions 1" and holds `queue-settled.side-b`; press it: the row goes and the name still reads "Sessions 1". Press `Escape` twice and `mod+shift+a`: it is still folded, and after `./attn instance stop-app` and `bridge --launch` too. Press `queue.role.sessions` again to unfold it. With agents of two roles, press `queue.chip.<section>` of one role: `queue.waiting-head`, `queue.agents-toggle` and the sections hold only that role, and the chip's name stays "<Role> <count>" with the count of all its agents. Press a second role's chip: both are on and the sidebar holds both roles. Press a chip again to turn it off, and `queue.chip.all` to show everyone; turning off the last chosen role does the same. Press two role chips and restart the app: both are still chosen.
- **The attention queue bar.** Press `mod+b`: `bridge wait '{"target":{"key":"queue-bar.pill"}}'` answers, named "1 waiting · side-a". Run `bridge hover '{"target":{"key":"queue-bar.pill"}}'`: `queue-bar.peek` answers and its rows in `bridge tree` name `side-a` and `side-b`. Press the pill: the agent palette opens. Press `Escape`. Press `mod+shift+a`: the agent palette opens again, since the attention queue sidebar is not showing. Press `Escape`. Press `mod+b` again: `sidebar.queue` is back.
- **A row's actions.** Run `bridge press '{"target":{"key":"queue-turn.side-a.actions"}}'`: `bridge wait '{"target":{"role":"menu","name":"Actions for side-a"}}'` answers, with `session.menu.priority` ("Mark priority"), `session.menu.rename`, `session.menu.reload` and `session.menu.close`. Press `Escape`: the menu closes. Run `./attn settings set queue_mode_enabled false` and press `sidebar.session.side-a.actions`: the same items. Press `session.menu.priority`: `wsctl list` shows `"priority": true` on `side-a`, and the menu's first item then reads "Unmark priority". Press it to clear the flag. Press `session.menu.rename`, `bridge type '{"text":"renamed"}'` (the old name starts selected) and `bridge key '{"chord":"Enter"}'`: `./attn agent list` shows `renamed`. Rename it back the same way, pressing `session.rename.save` in place of Enter. Pressing `session.rename.cancel` closes the field and sends nothing.
- **Resize by the edge.** Run `bridge drag '{"target":{"key":"sidebar.resize"},"by":[60,0]}'`: `./attn settings get sidebar_width` prints 300, and `bridge find '{"target":{"key":"sidebar"}}'` is 300 wide. Drag `"by":[-400,0]`: the setting prints 200, the narrowest. Run `./attn settings set sidebar_width ""` for the default 240.
- **Width steps.** Press `mod+alt+]`: `./attn settings get sidebar_width` prints 280 and `bridge find '{"target":{"key":"sidebar.width-label"}}'` reads "280px" until it leaves on its own. Press `mod+alt+[` twice: 200, labelled "200px is the narrowest". Press it again: `bridge state '{"of":"window"}'` shows the notice "The sidebar can't go below 200px." and the setting stays. The palette's "Widen the sidebar" and "Narrow the sidebar" do the same, and "Reset sidebar width" empties the setting. Press `mod+b` and then `mod+alt+]`: the notice says the sidebar is hidden and the setting stays. Press `mod+b` and clear the setting.
- **Width setting.** Open Settings with `mod+,` and press `settings.nav.general`. Press `settings.setting.sidebar_width`, press `mod+a`, type `360` and press `Enter`: `./attn settings get sidebar_width` prints 360 and the sidebar moves. Type `900` and press `Enter`: the field shows the daemon's reason and the setting stays 360. Run `./attn settings set sidebar_width 300`: the field shows 300. Press `settings.sidebar-width.default`: `./attn settings get sidebar_width` prints nothing, the sidebar is 240 wide and the button goes. Run `./attn settings set sidebar_width 900`: it exits 1 with `sidebar_width must be a whole number from 200 to 600, got "900"`.
- **Reorder desktops.** Read the `rect` of `sidebar.desktop.<first desktop>` and of `sidebar.session.side-b`, the second desktop's last row, with `bridge find`. Run `bridge drag '{"target":{"key":"sidebar.desktop.<first desktop>"},"by":[0,<dy>]}'`, where `<dy>` is `side-b`'s bottom edge minus the first desktop row's middle: `bridge state '{"of":"desktops"}'` lists the second desktop first. To put them back, read the rects again and drag the first desktop's row up by the second desktop row's top edge minus its own middle, a negative `<dy>`.
- **Proof.** In `$P`, keep `bridge state '{"of":"window"}'` after each step and `./attn settings get sidebar_width` after each width change, and capture `bridge shot '{"path":"<P>/desktop-sidebar.png"}'`, then `rail.png`, `queue-sidebar.png` and `queue-bar.png`, with `<P>` written out. Name each file for its way in, such as `sidebar-collapse-key-state.json`.

## Contexts

- **Durability across restarts**: sidebar width, flow shape, and harness logos persist as daemon settings; folded role sections and selected role filter chips persist locally in app preferences. Collapsed state is not kept: relaunch starts expanded when sessions exist and collapsed when none exist, with the agent list closed.
- **Linux**: the title bar sits under the window's own title bar without traffic lights. `session.toggleSidebar` is Ctrl+Alt+B, `sidebar.agentList` is Ctrl+Alt+A, `sidebar.wider` is Ctrl+Alt+], and `sidebar.narrower` is Ctrl+Alt+[ (`native/crates/attn-app/src/keymap.rs`).
- **Outposts**: an agent on an offline outpost keeps its row, marked offline, and is excluded from the waiting count.
- **Profiles**: the sidebar shows only the selected profile's desktops, agents, and crew. The profile pill switches profiles ([profiles.md](profiles.md)). Flow is shared across profiles today.
- **Performance and idle cost**: turn ages refresh every 30 seconds, and settling bars animate only during countdowns. Check rendering changes for idle repaints with `docs/internal/perf-testing.md`.
- **Harnesses**: each row shows its harness mark; with logos off, the attention queue sidebar still names the harness in hover text.
- **Keyboard and native input**: ⌘B, ⌘⇧A, ⌥⌘], and ⌥⌘[ reach the sidebar from terminals or the window (on macOS a focused text field keeps ⌘B). In the attention queue sidebar, ↑ and ↓ walk rows, and Escape clears the filter then closes the list.
- **Flow**: attention queue flow shows the attention queue sidebar and attention queue bar; desktop flow shows the desktop sidebar and rail. ⌘⇧A opens the agent list only in the attention queue sidebar. Both expanded sidebars share one width.
- **Accessibility**: the sidebar's list keeps focus while ↑ and ↓ move its reached row and names that row as its active descendant so VoiceOver reads each agent.

## Tests

- Wire: `native/crates/attn-app/tests/wire/sidebar.rs`, `native/crates/attn-app/tests/wire/queue.rs`.
- Scenario: `native-sidebar-session` and `native-agent-queue`.

## Gotchas

- With the sidebar collapsed or a tile filling the window, ⌥⌘] and ⌥⌘[ change nothing and raise a notice. "Reset sidebar width" still clears the setting.
- On a fresh instance with no session, the sidebar starts collapsed (the rail, or the attention queue bar in attention queue flow). It expands automatically when the first session appears and collapses when the last one goes. Launch an agent before judging expanded shapes.
- The title bar has no Home button. Go home with ⌘⇧H, `rail.home`, or `sidebar.home`. While `surfaces_enabled` and `modules_enabled` are on, the desktop sidebar uses the Home desktop's line instead of `sidebar.home`.
- The agent list's filter takes the keyboard when the list opens, so ⌘↑, ⌘↓, and ⌘B do nothing until Escape or a press moves focus out of it.
- ⌘⇧A opens the agent palette in desktop flow, on the attention queue bar, and while a tile fills the window. That is expected, not a failure of the agent list.
- The drag that reorders desktops needs its `<dy>` from fresh rects. A stored rect no longer matches once a row moves.
- Working but wrong: the bell's label is "Show Notifications" while the palette says "Show notifications".
