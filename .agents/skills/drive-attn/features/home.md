# Home screen

Home shows what needs the user's attention across all agents in a profile: agents that wait for an answer, open asks, pull requests, and agents that are running or snoozed. attn's own notifications, notices, and What's new belong here too. Home has two forms: the usual home screen, and the Home desktop that replaces it when the experimental settings `surfaces_enabled` and `modules_enabled` are both on. The Home desktop is a desktop with the id `<profile>/home`, where three modules draw the same content in tiles.

- **People:**
  - To open Home, people use `session.goToDashboard`, "Home" in the palette or in the sidebar, or the house button in the rail. The app also opens Home by itself when the user settles or snoozes the last owed attention turn.
  - On Home, each row opens its agent, ask, or pull request. "New" opens the launcher ([agent-launch.md](agent-launch.md)), and the gear button opens Settings.
  - Notifications open from the bell in the title bar, from "Show notifications" in the palette, or from the strip that a critical notification puts in the sidebar. While the attention queue sidebar is collapsed, the strip is in the queue bar. The collapsed sidebar of desktop flow has no strip.
  - What's new opens from "What's new" in the palette and from the button on Home's banner, which reads "Show me" on the home screen and "What's new" on the Home desktop.
  - People can open Home's modules on other desktops from the palette. "Show Sessions: Home in a tile" needs `modules_enabled`, and "Show attn in a tile" and "Show Pull requests in a tile" need `surfaces_enabled` too. "Show Sessions in a tile" opens a different screen: the Sessions module's sidebar.
  - For the Home desktop, the palette offers "Put Home back to its default".
- **Agents:** agents reach Home through what they do.
  - `attn ask` adds a row to Home ([asks.md](asks.md)), `attn turn open` puts the agent under "Your turn" ([queue-flow.md](queue-flow.md)), and `attn seed wait` adds a seed to the waiting list.
  - `attn module open` with `--desktop <profile>/home` puts a screen on the Home desktop, and `attn module push`, `undo`, and `restore` change the modules on the Home desktop ([modules.md](modules.md)).
  - `attn callout` can point at Home and at its gear button ([callouts.md](callouts.md)).
- **Triggers:** What's new opens by itself on the first start after a release that includes it. attn raises a notification in these cases:
  - **Critical:** a plugin or module program that attn stopped restarting, and a seed whose tender could not be resumed.
  - **Warning:** a failed background task, a stalled reader of attn's event log, a conflict in the Notebook or in an attn doc, a login environment that could not be read, a refused PTY host, conversations that attn could not keep whole, and the first cleanup of idle, unmerged worktrees on a machine ([worktrees.md](worktrees.md)).
  - **Information:** a newer release, an update that an agent asked for, a session that the attention supervisor closed, and an update of Codex.

## Differs

- **Flow:** in desktop flow, Home groups agents by state. In attention queue flow, "Your turn" comes first and settled agents follow by state. Snoozed agents have their own group in both flows.
- **At the start:** the app starts on the home screen. When the Home desktop replaces it, the app starts on a desktop.
- **Who is listed:** Home lists agents that have a tile on a desktop. In attention queue flow, Home also lists hidden agents while `queue_show_hidden_sessions` is on. A crew member can be owed an attention turn only while `queue_crew_enabled` is on.
- **"Take me to the next agent that needs you":** attn checks this box only when settling or snoozing the last owed attention turn opens Home. The user can also check or clear the box, on the Home desktop with the Sessions tile's O key too. Going Home in any other way or opening an agent clears the box, and its state is not kept across a restart. On the Home desktop, this option works while the Sessions tile is on the desktop shown.
- **Activity line:** on the home screen, an agent's activity line dims once it is older than three refresh intervals, and its label for screen readers says "as of" with a time. The Home desktop shows an old line like a new one.
- **`waiting-section`:** the Sessions module's `home` screen lists waiting seeds with the soonest deadline first. The home screen has no waiting list.
- **What's new:** on this machine, the app records which release of What's new it has shown and whether the home screen's banner was dismissed. The banner in the Home desktop's attn tile tracks its dismissal separately as a home setting, so dismissing one banner does not dismiss the other.
- **Notices:** a notice disappears after 6 seconds, or after 10 seconds when it offers to bring back a session that the attention supervisor closed or text that attn could not keep. Resting the pointer on a notice keeps it on screen only when the notice offers something, and the timer starts over when the pointer leaves.
- **Profiles:** Home shows the selected profile's agents, asks, and pull requests. A notification about one profile's agent, seed, or Notebook appears only in that profile, while a notification about attn itself appears in all profiles. The bell's count includes only notifications shown in the selected profile.
- **Outposts:** while an outpost is offline, an agent on that outpost stays last under "Your turn" and the home screen counts it separately as unreachable. A snoozed agent on an offline outpost has no unsnooze button.
- **The Home desktop:** the Home desktop has no number, stays when empty, and cannot be closed or renamed. Its own three tiles cannot pop out. In every other way, the Home desktop works like any other desktop ([desktops.md](desktops.md)).
- **Island tiles:** the Home desktop always uses island tiles. While `surfaces_enabled` and `modules_enabled` are both on, people can choose island tiles for other desktops with "Tile look" in **Settings → Appearance** or in the palette.
- **Sidebar:** in the desktop sidebar, the Home desktop's row replaces the Home button. The attention queue sidebar keeps its Home button.
- **Idle cost:** for an attention turn's age or a deadline, the app wakes only when the displayed text changes. While the notice about GitHub's rate limit is showing, that notice wakes the app every second.

## Traps

- Once an instance has shown this release's What's new, the instance does not open What's new by itself again, even after `make install` or a cleaned data folder. The app stores that state in its `prefs.json`, and the first check removes the two What's new entries.
- After a first start, What's new covers the app, so pressing anything on Home does nothing until you press Escape. The word `app` closes What's new.
- The bell's count is the `value` of `titlebar.notifications`. `bridge tree` shows values and states, but `bridge find` does not. While the notifications panel is open, the bell is not in the tree.
- With `surfaces_enabled` and `modules_enabled` both on, `state window` reads `view == "Desktop"` on Home, and each element's key starts with its tile key, such as `tile.tile-module-sessions-home:follow`.
- On the Home desktop, the Sessions tile's own keys, such as N and O, work only while the Sessions tile is active. On a Home desktop that has never been used, no tile is active, so press the Sessions tile first. The attn tile has keys of its own in the same way: W or Enter opens What's new, D dismisses its banner, and T opens Settings.
- In a narrow window, the Home desktop's last tiles sit off screen, so pressing them fails. Widen the window, or press the tile's row in the sidebar.
- The callout anchor `settings-button` exists only on the home screen, because the Home desktop's gear button belongs to a module.
- A seed's notification says that its tender could not be resumed, but does not give the reason. Run `attn seed show` to find the reason.
- Known fault: an agent that was quiet for more than a minute can show as idle for an instant when it receives a prompt. That brief idle state opens an attention turn, so the agent appears under "Your turn" while it works, and its answer opens another attention turn after a settle. Wait for `working`, and then wait until the agent stops working, before a step that settles the agent.

## By hand

- **Parked plugin or module program:** install a plugin whose program exits at once. After ten restarts (about two minutes), `attn plugin list` shows the plugin as parked and the critical strip names it. Run `attn plugin uninstall` to remove the plugin.
- **"Retry" and "Open session" on a failed activity summary, and "Resume" on an attention supervisor close:** each action needs a real model call or a real close by the attention supervisor ([model-calls.md](model-calls.md), [ledger.md](ledger.md)). "Retry" reads "Retrying…" while it runs, and the other two close the panel and open the session.
- **"Update" on a newer release:** pressing "Update" installs over the instance, so press this button only on a machine made for that ([instances.md](instances.md)).
- **"Resume here" on a wait:** this action needs a tender whose conversation can be resumed on this machine. The agent comes back in a tile, and the wait stays on its seed.
- **Offline outpost:** connect an outpost, open an attention turn for an agent on that outpost, and stop the outpost ([outposts.md](outposts.md)). The agent's row moves to the end, and on the home screen "unreachable" shows in the group's heading.
- **GitHub's rate limit:** the mock GitHub has no rate-limit mode, so the rate-limit notice needs a real GitHub rate limit.
