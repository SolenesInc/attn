# Settings

Settings lets you change how attn looks and works in a dialog that saves each change as you make it. People and agents can also read and change the same settings with `attn settings`. This card covers the settings dialog, the command, the Appearance, Updates, and Experimental pages, and the model picker. Every other page belongs to the feature that it configures.

- **People:**
  - `ui.openSettings` opens the settings dialog from anywhere and closes it again. You can bind `ui.openSettings` to another key, but you cannot leave `ui.openSettings` without a key. You can also open Settings from "Settings" in the palette, or from the gear or Settings button on Home ([home.md](home.md)).
  - `ui.increaseFontSize`, `ui.decreaseFontSize`, and `ui.resetFontSize` change the text size of the whole app without opening the settings dialog.
  - You can turn each experimental feature on or off from the palette. The palette shows a feature's command only when the search names that feature ([palette.md](palette.md)).
  - You start an update from "Update attn" in Updates or in the palette, or from "Update" on a notification. That notification comes either from an agent that asks for an update or from attn when a release is out. Once an update starts, a band under the title bar shows the update's progress and how it ended.
  - When an agent changes a setting, the open settings dialog shows the new value at once, and a new theme, color scheme, or text size repaints the window.
- **Agents:** agents run `attn settings`, or call the `settings_list`, `settings_get`, and `settings_set` tools. An agent asks the user for an update with `attn update request`, and `attn update status` reports how attn was installed and how the last update ended.
- **Triggers:** a release app or release binary checks for a newer version when its daemon starts, every six hours after that, and when `update_channel` changes. An install follows releases or nightlies, never both: the line of its own version until somebody picks one under Get in Updates.

## Sections

Press `settings.nav.<section>` to open a page. The table lists the section ids in navigation order, along with the feature that owns each page.

| Group | Sections |
| --- | --- |
| attn | `general` is Appearance. `desktop` is Files and locations ([worktrees.md](worktrees.md), [notebook.md](notebook.md), [markdown.md](markdown.md)). `profiles` holds the instructions of the shown profile ([agent-guidance.md](agent-guidance.md)). `browser` ([browser.md](browser.md)). `hygiene` is Attention queue ([queue-flow.md](queue-flow.md), [pull-requests.md](pull-requests.md)). |
| Agents | `agents` is Agents and models ([harnesses.md](harnesses.md), [asks.md](asks.md)). `chat`, `approvals`, and `models` ([harnesses.md](harnesses.md)). `decision` ([queue-flow.md](queue-flow.md)). `backgroundAgents` ([agent-state.md](agent-state.md), [usage.md](usage.md)). `delegation` and `skills` ([delegation.md](delegation.md)). `costs` ([model-calls.md](model-calls.md)). |
| Connectivity | `connectivity` is GitHub hosts ([pull-requests.md](pull-requests.md)). `machines` ([outposts.md](outposts.md)). `phones` ([phones.md](phones.md)). `senders` is Clients ([quick-capture.md](quick-capture.md), [model-calls.md](model-calls.md), [external-mcp.md](external-mcp.md)). |
| Extensions | `plugins` ([harnesses.md](harnesses.md)). |
| System | `updates` and `experimental`. `backgroundTasks` is Task runner, and `eventBus` is Event bus ([diagnostics.md](diagnostics.md)). `analytics` ([telemetry.md](telemetry.md)). |

## The model picker

The model picker (`settings.route-picker`) lets you choose a harness, a model, and an effort, and opens from a model chip (`settings.route.<id>`). Delegation, Manage crew, automations, chats, and several Settings pages all use this picker.

- **Stored choice and highlight:** the picker puts a checkmark on the stored choice, while a separate highlight moves with the arrow keys. In the accessibility tree, `selected` marks the stored row. Keyboard focus stays on `settings.route-picker.filter`, whose `activeDescendant` names the highlighted row.
- **What a pick saves:** moving through the picker saves nothing. Picking a model saves the harness with that model and drops the stored effort when the harness or the model changes. The model chip in an open chat instead keeps the effort when the new model is on the same harness and offers that effort. Picking an effort saves the marked model with it.
- **Defaults:** there is no row named "Default". Instead, the picker puts a checkmark on what the harness would run by itself. Picking that model saves its exact id, so the choice stays on that model when the default changes. Picking the default effort stores no effort.
- **Terminal or chat:** the switch between terminal and chat shows in Delegation and Manage crew while any harness can run in chats, or when the stored choice is a chat.
- **Typed models:** you can type a model that appears in no list, but only for a terminal harness that accepts any model id. When that harness lists its models and the typed one is not among them, attn asks the harness once more, then refuses the model and names the ones to pick from.
- **In a chat:** the model chip also has a shortcut, which its description names. Escape then returns to the composer instead of the chip.
- **Harnesses that need setup:** [harnesses.md](harnesses.md) describes "Connect" and "Download" on a row, as well as choosing a provider for Attnx.
- **Session activity model:** in Background agents, the picker lists providers instead of harnesses. A stored provider that this daemon cannot run stays in the list, disabled, and reads "Unavailable on this daemon".

## Differs

- **Saving:** a switch or a choice saves as soon as you press it. A text field saves on Return, when focus leaves the field, and when the dialog closes. "Saved" appears only after the daemon has kept the value.
- **Refused values:** leaving the field does not send a refused value again. attn sends the value again when you change it, press Return or Retry, switch sections, or close the dialog.
- **Empty value:** `attn settings set <key> ""` restores the default of a switch and of every setting whose default is not empty.
- **Secrets:** for a secret setting, attn shows both people and agents where attn keeps it, never its value.
- **Parts behind other settings:** Tile look and Opening files need `modules_enabled`. Because the app keeps Tile look on this machine, `attn settings` does not list Tile look.
- **Profiles:** most settings apply to every profile, including Flow (`queue_mode_enabled`). `attn settings list` marks the few settings that belong to one profile. For those settings, `attn settings` uses the session's profile when run inside a session, and needs `--profile` outside a session when there are several profiles.
- **Outposts:** the home decides home settings for every machine, and each outpost keeps a copy that it can read while the home is away. Changing a home setting on an outpost updates that setting at the home. A machine setting, such as a harness's program or the worktree sweep, stays on the machine where it was set. Profile settings live at the home and cannot be read on an outpost. After `attn enrollment leave`, the outpost returns to the values from before it was paired.
- **Updates:** attn rebuilds a named instance from the worktree it was installed from, and builds a source install from the newest `main` of the repository it came from. Neither checks for releases. Because the home updates its outposts, an app on an outpost's own daemon has no "Update attn" in the palette or in Updates. A machine that dials its home behaves differently ([outposts.md](outposts.md)).
- **Restart:** the settings that `attn settings` lists live in the daemon, and the app keeps Tile look. Both survive any restart. The settings dialog keeps its last section and search only while the app runs.
- **Harnesses:** a harness has one program setting for terminals and a separate one for chats, and a chat never reads the defaults for terminals ([harnesses.md](harnesses.md)).

## Traps

- "Update attn", "Update" on a notification, and "Retry" on the update band start a real update. A real update rebuilds a named instance and restarts its app. A check may press those controls only where attn refuses the update, or instead run `attn update start --staged` on a folder that fails.
- Setting `attnx.openai_key`, `attnx.anthropic_key`, or `attnx.opencode_key` sends the key to its provider over the internet before attn saves it. Never set any of these keys to a made-up value.
- The settings dialog first opens on GitHub hosts, not on Appearance.
- A search left in the search field hides sections that do not match, so clear the search field before pressing a section that is not showing.
- Space presses the focused button or model chip, and Return does not.
- `settings.autosave` is always present in the accessibility tree and has an empty name when no save status is showing. The "Saved" status disappears after less than two seconds.
- The app draws at scales from 70% to 150%. Although attn accepts `uiScale` values from 0.5 to 2, the app shows any value outside 70% to 150% as 100%.
- Element positions reported by `bridge` do not grow with the text size. At 110% text size, a window 1200 wide reads as 1091.
- Known fault: if the program for a chat harness goes missing while the app is running, the model picker shows a file error instead of "Download". Restart the app to see the setup.
- Known fault: on Linux, the model picker's footer shows `⌘↑↓` for changing the harness, but the key is Ctrl with the arrows.

## By hand

- **A full update:** commit everything in the worktree that the instance was installed from, then press "Update attn". The update band goes through building, staging, and applying. The app quits and restarts, and the band reads "attn is now running …" and closes after five seconds. Once the band closes, it does not return for that update when you restart the app. attn still builds a named instance even when it already runs that commit, and in that case the band ends with "Already running …".
- **A release offer:** this check needs a release app or release binary whose release source has a newer build. The `notifications.row.update_available:<version>` notification offers "Update", and the button in Updates reads "Update to <version>". Changing Get between Releases and Nightly drops the offer of the other line.
- **Updating a home from the machine that dials it** ([outposts.md](outposts.md)): under `settings.updates.machines`, Updates lists the home, this machine, and each outpost with its build. After the update, any machine that did not follow says why and may show its own button.
- **Settings on an outpost** ([outposts.md](outposts.md)): on the outpost, `attn settings list` prints `set at the home` beside each home setting. If you set `theme` on the outpost, the home gets the new value. If you set `worktree_sweep_enabled` on the outpost, the home keeps its own value. When you stop the bridge, you can still read `theme` on the outpost, but setting `theme` fails.
- **No update on an outpost:** open the app on an outpost that the home connects to. The palette does not find "Update attn", and Updates shows the install as Outpost with no button.
- **Setup and providers in the picker:** follow `chat-sign-in` and "Connecting a provider in a chat" in [harnesses.md](harnesses.md).
