# Home screen

The home screen is the dashboard of what asks for the user's attention across
agents, with notifications. Its Sessions card lists the profile's sessions by
what they need: in attention queue flow the agents that are owed a turn come
first, and in desktop flow sessions are grouped by state. Snoozed agents wait in
their own group until they are due. Home also shows open asks, the chief, and
pull requests waiting on the user, while the notifications popover holds what
attn itself needs the user to know. The app opens on home; with the experimental setting `surfaces_enabled` on, home is the Home desktop instead (`home-desktop`).

## Sub-features

- `dashboard`: the Sessions card grouped by state, or "Your turn" followed by "Settled" in attention queue flow.
- `all-settled`: attention queue flow's "All settled" banner showing running agents and the "Take me to the next agent that needs you" switch.
- `snoozed-group`: snoozed agents ordered soonest first, each with its due time and an unsnooze button.
- `home-cards`: the Asks group and Pull Requests card ([asks.md](asks.md) and [pull-requests.md](pull-requests.md)).
- `notifications`: popover of attn's own notifications, newest first, with unread markers, expandable details and actions, and "Mark all read".
- `critical-strip`: an unread critical notification banner pinned at the top of the sidebar.
- `whats-new`: the release intro dialog shown on a new version and the home banner that replays it.
- `toasts`: short-lived error notices and undo offers in a corner of the window with clickable action buttons.
- `view-tiles`: built-in `attn`, `sessions`, and `pull-requests` views rendered in markdown tiles on any desktop when `surfaces_enabled` is on ([markdown.md](markdown.md)).
- `waiting-section`: the Waiting list of open seed waits in the Sessions view and in the Sessions module's `home` screen, soonest deadline first, with Wake now, Cancel, Resume here, and Hand over controls.
- `home-desktop`: the dedicated Home desktop with island tiles that replaces the legacy home screen while `surfaces_enabled` is on: the three built-in views, or the module tiles `about/attn`, `sessions/home` and `pull-requests/pull-requests` while `modules_enabled` is on too.

## How to get to it

### People

- Shortcut: ⌘⇧H (`session.goToDashboard`, `native/crates/attn-app/src/keymap.rs`).
- Palette (`native/crates/attn-app/src/palette/commands.rs`): `home` ("Home"), `notifications` ("Show notifications" / "Hide notifications"), `whats-new` ("What's new"). With `surfaces_enabled` on and `modules_enabled` off: `view-attn` ("Show attn in a tile"), `view-sessions` ("Show Sessions in a tile"), `view-pull-requests` ("Show Pull requests in a tile"). With both on, the modules' `module-tile-<module>/<screen>` commands take their place with the same titles, except that `module-tile-sessions/home` is "Show Sessions: Home in a tile", because "Show Sessions in a tile" is the module's sidebar screen ([modules.md](modules.md)). While `surfaces_enabled` is on: `put-home-back`, `tile-look-islands`, and `tile-look-flush` (`close-desktop` is omitted on Home).
- Sidebar & title bar: `sidebar.home` (`native/crates/attn-app/src/sidebar/mod.rs`; replaced in the desktop sidebar by `sidebar.desktop.<profile>/home` while the Home desktop is enabled), `rail.home` (`native/crates/attn-app/src/sidebar/chips.rs`), bell `titlebar.notifications` ("Show Notifications", value is unread count), and critical strip `sidebar.critical`.
- Legacy home screen (`native/crates/attn-app/src/home/mod.rs`): session rows `home.session.<session>`, snoozed toggle `home.group.snoozed.toggle`, `home.session.<session>.unsnooze`, follow checkbox `home.follow`, intro banner `home.intro-banner.replay` / `home.intro-banner.dismiss`, "New" (`home.new`, [agent-launch.md](agent-launch.md)), and settings gear `home.settings` ([settings.md](settings.md)).
- Home desktop & view tiles (`surfaces_enabled` setting, `native/crates/attn-app/src/home/`): `<profile>/home` holds island tiles (`tile.<id>.edge`): `tile-view-attn`, `tile-view-sessions` and `tile-view-pull-requests` while `modules_enabled` is off, or `tile-module-about-attn`, `tile-module-sessions-home` and `tile-module-pull-requests-pull-requests` while it is on; Settings → Appearance → Tile look (`settings.row.tile-look`) chooses Islands or Flush on other desktops. View controls use `tile.<tile id>.view.<part>[.row.<n>].<command>` (click or ↩ runs `open`; actions include `approve`, `merge`, `mute`, `mute-author`, `mute-repo`, `unsnooze`, `refresh`, `dismiss-whats-new`, `wake-now`, `cancel-wait`, `new-session`, `choose-harness`, `follow`, `settings`, `whats-new`, `resume-here`, `hand-over`). View tiles cannot pop out (⇧⌘O leaves them in place).
- Notifications panel (`notifications.panel`, `native/crates/attn-app/src/notifications/view.rs`): click a row head to expand and mark read, click row action buttons, or click "Mark all read" (`notifications.mark-all`).
- What's new (`whats-new-dialog`, `native/crates/attn-app/src/whats_new/mod.rs`): ← / → step through slides, Enter advances, and Escape closes for this release.
- Toasts (`notice.text`, `notice.offer`, `native/crates/attn-app/src/shell.rs`): click an offer's button to run its action (such as Undo).
- Where people see what agents do: each row's state, activity line, turn age, due time, waiting list, and running agents under "All settled".
- Their own shell: `attn settings set surfaces_enabled true` ([settings.md](settings.md)) and `attn view export attn --json` ([markdown.md](markdown.md)).

### Agents

`attn view show` and `view hide` default to the Home desktop, and `view edit` and `view restore` change the built-in views it shows, with `surfaces_enabled` on ([markdown.md](markdown.md) lists the verbs). What agents do also shows here: Home groups agents by state ([agent-state.md](agent-state.md)), `attn ask` adds a row to Asks ([asks.md](asks.md)), and `attn turn open` puts the agent under "Your turn" ([queue-flow.md](queue-flow.md)). `attn callout` can point at the `home` and `settings-button` anchors ([callouts.md](callouts.md)).

### Triggers

- attn raises a notification when a duty needs the user: failed background task (`internal/daemon/notifications.go`), stalled durable event-log consumer (`internal/daemon/bus_pin_alarm.go`), parked plugin (critical, `internal/daemon/plugin_runtime.go`), notebook conflict copy (`internal/daemon/notebook_sync.go`), unresumable tender (critical, `internal/daemon/tender_resume.go`), failed login-environment capture (`internal/daemon/login_env.go`), rejected PTY host (`internal/daemon/pty_settings.go`), requested update (`internal/daemon/update_run.go`), newer release (`internal/daemon/update_status.go`), attention-supervisor close with "Resume" (`internal/daemon/supervisor_close_notification.go`, [ledger.md](ledger.md)), Codex update (`internal/harness/internal/codex/update.go`), incomplete kept conversation (`internal/daemon/conversation_keep.go`), and a parked module program, "Program stopped: <program> of <module>" (critical, `internal/daemon/module_programs.go`).
- The app opens What's new automatically when the current release's intro has not been shown (`native/crates/attn-app/src/whats_new/mod.rs`).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched fresh as [../SKILL.md](../SKILL.md) says. Then run `bridge wait '{"target":{"key":"home"}}'`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`.
- The steps press the macOS chords. On Linux press `mod+alt+k` for `mod+shift+k`, `mod+alt+h` for `mod+shift+h`, `mod+alt+e` for `mod+shift+e` and `mod+alt+b` for `mod+b`.
- The app keeps What's new and its banner in its own prefs, `~/.config/<bundle id>/` on Linux, apart from the instance's data. A freshly installed instance greets with What's new. One that already showed this release does not, and the first step is unreached there.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-home.XXXX) && echo "export P=$P" >> $DRIVE_ENV`. Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-home-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`. Save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "question", "actions": [{"type": "reply", "text": "Which option do you want?"}]}
]}
```

- Start the agent after the What's new steps: `wsctl add-session --cwd $A --agent claude --label home-a --id home-a --place`.

`<terminal>` is the agent's terminal id from `wsctl list`.

- **What's new on a fresh app.** Before anything else, `bridge wait '{"target":{"key":"whats-new-dialog"}}'` answers, a dialog named "What's new". `whats-new.count` reads "1 of 3" and `whats-new.title` "A new look". `whats-new.scene` is an image named for the step. Press `Right`: "2 of 3", titled "More colors". Press `Right` again: "3 of 3", titled "A new launcher", with the button "Got it"; one more `Right` stays there. Press `Left`: "2 of 3". Press `Escape`: the dialog goes and `home.intro-banner` shows on home.
- **Replay and dismiss the banner.** Run `bridge press '{"target":{"key":"home.intro-banner.replay"}}'`: the tour opens on "1 of 3". Press `Escape`, then press `home.intro-banner.dismiss`: `home.intro-banner` goes. Quit and launch the app again: neither the tour nor the banner shows.
- **What's new from the palette.** Press `mod+shift+k`, run `bridge type '{"text":"whats new"}'` and press `Enter`: `whats-new-dialog` shows on "1 of 3". Press `whats-new.shortcuts`: the tour closes and the keyboard shortcuts dialog shows. Press `Escape`.
- **Home groups agents by state.** `bridge wait '{"target":{"key":"home.session.home-a"}}'` answers inside `home.group.waiting`, or the group for the state `wsctl list` shows.
- **Open an agent from home, and home with the key.** Run `bridge press '{"target":{"key":"home.session.home-a"}}'`: `bridge state '{"of":"window"}'` shows `view: "Desktop"` and `on_screen: "home-a"`. Press `bridge key '{"chord":"mod+shift+h"}'`: `view` is `Home`.
- **Home from the palette, the sidebar and the rail.** Open `home-a`, press `mod+shift+k`, type `Home` and press `Enter`: `view` is `Home`. Open `home-a` again and run `bridge press '{"target":{"key":"sidebar.home"}}'`: `view` is `Home`. Open it again, press `mod+b` and run `bridge press '{"target":{"key":"rail.home"}}'`: `view` is `Home`. Press `mod+b` to expand.
- **Snoozed agents.** Run `./attn session snooze home-a --until 1h`. It prints `home-a snoozed until <instant>`. `bridge wait '{"target":{"key":"home.group.snoozed.toggle"}}'` answers, and `bridge tree` shows it collapsed. Press it: the tree shows it expanded, and `home.session.home-a` shows with its due time in `home.session.home-a.when`. Run `bridge press '{"target":{"key":"home.session.home-a.unsnooze"}}'`: `./attn session list --tree` no longer shows `snoozed until` for `home-a`, and the snoozed group goes.
- **Your turn.** Run `./attn settings set queue_mode_enabled true`: `home.session.home-a` shows inside `home.group.turns`. attn opened the agent's turn again when the snooze ended.
- **All settled, then the next turn.** Open `home-a` and press `mod+shift+e` ([queue-flow.md](queue-flow.md)). The app goes home: `bridge wait '{"target":{"key":"home.all-settled"}}'` answers and `bridge tree` shows `home.follow` checked. Run `wsctl input --id <terminal> --text "question" --enter`. When the agent stops, `bridge state '{"of":"window","expect":{"on_screen":"home-a"}}'` answers.
- **Stay home instead.** Settle `home-a` again, then run `bridge press '{"target":{"key":"home.follow"}}'`: the tree shows it unchecked. Send `question` again. The user stays home, and the row returns under `home.group.turns`.
- **The notifications panel.** `bridge find '{"target":{"key":"titlebar.notifications"}}'` is the bell, named "Show Notifications", its value the unread count. Press `mod+shift+k`, run `bridge type '{"text":"show notifications"}'` and press `Enter`: `bridge wait '{"target":{"key":"notifications.panel"}}'` answers, and on the baseline `notifications.state` reads "No notifications.". Press `Escape`: the panel goes and the bell has the keyboard. While the panel is open the window is inert behind it, so the bell is not in `bridge tree`. A click outside the panel closes it.
- **Read a notification.** Raise a critical notification with a plugin that attn gives up restarting.
  1. Run `C=$(mktemp -d /tmp/drive-attn-home-crash.XXXX) && echo "export C=$C" >> $DRIVE_ENV`.
  2. Write `$C/attn-plugin.toml` with `name = "home-crash"`, `version = "0.0.1"`, `attn_api_version = 7`, and a `[plugin]` table that holds `kind = "executable"` and `path = "crash.sh"`.
  3. Write `$C/crash.sh` as `#!/bin/sh` followed by `exit 1`, and make it executable.
  4. Write `$C/package.json` as `{"name":"home-crash","version":"0.0.1","private":true}`.
  5. Run `./attn plugin install --path $C`.

  About two minutes later `./attn plugin list` shows `home-crash` with `runtime_phase` `parked` and `restart_attempt` 10, and `bridge wait '{"target":{"key":"sidebar.critical"}}'` answers above `sidebar.home`, named "1 unread critical notification: Plugin stopped: home-crash. Open notifications.". A wait gives up after 30 s, so repeat it. Press the strip: the panel opens, and its row `notifications.row.<id>` has the value "critical, unread". Press `notifications.row.<id>.head`: `notifications.row.<id>.detail` shows, the row's value turns "critical", and the strip goes.
- **Mark all read.** Run `./attn plugin uninstall home-crash`, then install the plugin again. When the strip comes back, press the bell, then `notifications.mark-all`: every row loses "unread" and "Mark all read" is disabled. Press `Escape`: the bell's value is 0. Run `./attn plugin uninstall home-crash`.
- **A toast.** Press `mod+shift+k`, type `Sort desktops` and press `Enter`. `bridge wait '{"target":{"key":"notice.offer"}}'` answers, named `Desktops sorted Undo`. Press it: its name ends in `✓ Done`. Undo puts the desktops back in the order they had before the sort ([desktops.md](desktops.md)). With one or two desktops, that order may already be the sorted one, so the order proves nothing there.
- **Settings and a new agent from home.** Run `bridge press '{"target":{"key":"home.settings"}}'` and `bridge press '{"target":{"key":"home.new"}}'`: each opens its feature, whose recipe is in its own file ([settings.md](settings.md), [agent-launch.md](agent-launch.md)).
- **Views in tiles.** This step needs the mock GitHub's pull requests ([pull-requests.md](pull-requests.md)). Run `./attn settings set surfaces_enabled true`, `./attn settings set modules_enabled false` and `./attn settings set queue_mode_enabled true`, settle `home-a`, and open its desktop. Four tiles need a wide window: start Xvfb with `-screen 0 2560x1300x24` and run `bridge set_window_bounds '{"logicalBounds":{"x":0,"y":0,"width":2400,"height":1200}}'`. Press `mod+shift+k`, type `Show attn in a tile`, and press `Enter`. Do the same for `Show Sessions in a tile` and `Show Pull requests in a tile`. Each docks to the right of the active tile. `bridge state '{"of":"desktops"}'` shows three `markdown` tiles with `{"view":…}` params beside the terminal. Press `mod+alt+=` until every tile is on screen. `bridge tree` holds a `Settings` button inside `tile.tile-view-attn`, the follow checkbox (`tile.tile-view-sessions.view.<part>.follow`) inside `tile.tile-view-sessions`, and inside `tile.tile-view-pull-requests`, an `Approve` control on each pull request row whose `commands` lists `approve`. Tab to each and press `space`. Follow toggles, `Settings` opens its dialog, and `Approve` sends `view_run` with `command: approve` and the row's id (the daemon log names the PR and the control shows done). `Merge` asks "Merge PR #<n>?" first. With follow checked, send `question` to `home-a`: when the agent stops, `on_screen` is `home-a`, as from home. Run `Show Sessions in a tile` again: the window's `keyboard.pane` is `tile-view-sessions`, and no second tile docks. With `surfaces_enabled` off, the palette offers none of the three, and the daemon refuses a view tile, naming the setting.
- **Proof.** In `$P`, keep `bridge state '{"of":"window"}'` after each way home, the `./attn` commands' output and exit codes, and `bridge tree` after each step on home. Capture `bridge shot '{"path":"<P>/home.png"}'` with the agent in a state group, `<P>/home-all-settled.png` with "All settled", `<P>/critical-strip.png` with the strip, `<P>/notifications.png` with the panel open and `<P>/whats-new.png` with the tour open, with `<P>` written out. Name each file for its way in, such as `home-key-window.json`.

## Contexts

- **Durability across restarts**: sessions, turns, snoozes, and notification read state persist in the daemon. The app stores What's new dismissal and tile-look preference locally. The follow checkbox is not kept: attn checks it only when settling or snoozing the last turn, and clears it on navigation. Turning `surfaces_enabled` off moves extra tiles from Home onto the first desktop. Turning `modules_enabled` on or off swaps Home's three built-in tiles in place, and leaves a `sessions/sessions` tile the person docked alone.
- **Linux**: `session.goToDashboard` is Ctrl+Alt+H (`native/crates/attn-app/src/keymap.rs`).
- **Outposts**: an agent on an offline outpost is marked offline on home, never appears under "Your turn", and has no unsnooze button.
- **Profiles**: home lists the selected profile's sessions and asks. Profile-scoped notifications appear only in their owning profile; daemon-wide notifications (such as a stopped plugin) appear in every profile, and the unread count follows the selected profile.
- **Performance and idle cost**: home refreshes turn ages every 30 seconds, waiting deadlines every minute, and the GitHub rate-limit banner every second only while shown. Check rendering changes for idle repaints with `docs/internal/perf-testing.md`.
- **Keyboard and native input**: ⌘⇧H reaches home from anywhere, including text fields. What's new takes ←, →, Enter, and Escape (→ stops on the last slide; Enter or Got it closes it).
- **Flow**: desktop flow groups Sessions by state; attention queue flow puts "Your turn" first, "Settled" below, and "All settled" when no turn is owed. Snoozed agents show in both.

## Tests

- Wire: `native/crates/attn-app/tests/wire/home_desktop.rs`, `native/crates/attn-app/tests/wire/home.rs`, `native/crates/attn-app/tests/wire/notifications.rs`, `native/crates/attn-app/tests/wire/view_tiles.rs`, `native/crates/attn-app/tests/wire/module_about.rs`, `native/crates/attn-app/tests/wire/module_pull_requests.rs`, `native/crates/attn-app/tests/wire/module_sessions_home.rs`, `internal/daemon/view_commands_wire_test.go`, `internal/daemon/module_source_wire_test.go`.
- Scenario: `native-agent-queue` (All settled and wake).
- Migration: `internal/store/home_desktop_migration_test.go`.

## Gotchas

- Cleaning and reinstalling an instance does not reset the app's own What's new preference, so a reused instance skips the fresh intro and its replay banner. Opening it from the palette does not prove automatic opening or banner controls; keep those steps and report them as unreached when the release was already seen.
- The baseline raises no notification, and the panel reads "No notifications.". The read steps raise one with a plugin that exits at once. Other notification sources require real conditions (outposts, release installs, stalled consumers, background task failures, or supervisor closes), so row action buttons like Retry or "Resume" stay undriven on the baseline.
- No toast carries a session today, so a toast's button only runs its action.
- The attention queue bar has no bell. Open the panel from the palette. Only a critical notification shows on the bar, as the strip.
- ⌘⇧H, the Home row, and the palette's Home leave the follow checkbox clear. Only settling or snoozing the last turn ticks it, so a test of "the next turn takes me there" starts from a settle.
- A toast fades six seconds after it appears unless the pointer rests on it. Press it right away, or read it with `bridge wait` first.
- The palette title "What's new" has an apostrophe, which breaks the single-quoted JSON as written. Typing `whats new` matches the command through its keywords.
- The mock GitHub has no rate-limit mode, so the rate-limit notice in a Pull Requests view tile shows only in `view_tiles.rs`.
- Working but wrong: the bell's label is "Show Notifications" while the palette says "Show notifications".
