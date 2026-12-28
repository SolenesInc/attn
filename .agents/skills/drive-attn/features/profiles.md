# Profiles

A profile keeps one part of your work separate from the rest. Everything belongs to one profile for life, and what is in one profile does not exist in another. The window shows one profile at a time, and attn always keeps at least one profile.

| Belongs to one profile | Shared by every profile |
| --- | --- |
| Desktops and their tiles, agents and shells, and the ledger | The flow, the keyboard shortcuts except those of module commands, and every setting that `attn settings list` does not mark as a profile setting |
| The garden, the crew (each profile has its own Chief), automations, asks, notifications, and bots | Outposts |
| Drafts, quick captures, Recent folders, and the order of the palette's commands | The list of GitHub pull requests, with its muted repositories and authors |
| Paired phones, senders, and MCP clients, modules, surfaces, artifacts, and the log of model calls | The default Notebook folder, until a profile gets a folder of its own |

- **People:**
  - `profile.switch`, the profile pill in the title bar, and the palette command "Switch profile" open the profile switcher, which lists the most recently used profile first.
    - Click a row, or move the highlight with ↑ and ↓ and press Enter, to switch profiles.
    - Press `n` to name a new profile, `r` to rename the highlighted profile, or Backspace to delete the highlighted profile. Each row also has rename and delete buttons. Before deleting a profile, attn asks you to confirm.
    - While you hold the modifier keys of `profile.switch`, each further press moves the highlight to the next profile. Releasing the modifiers switches to the highlighted profile, and pressing Escape cancels.
  - In the palette, "Switch to <name>" goes straight to one of the other profiles.
  - In their own shell, people pass `--profile <name|id>` to name the profile for a command that works in one profile. A command needs `--profile` only while attn has more than one profile. `attn settings list` marks which settings are profile settings.
- **Agents:** an agent's commands act in the profile of its session regardless of which profile the window shows, so an agent needs no `--profile` and cannot name another profile.
  - When an agent names another profile's agents, asks, or automations, attn responds as if they did not exist.
  - When an agent names another profile's seed or desktop, attn refuses the command and reports the name of the profile that owns that seed or desktop.
- **Triggers:** when the daemon first starts on a home created before profiles existed, it moves everything into that home's first profile before the app connects. Each earlier desktop remains a desktop: the first nine get numbers 1 to 9, and the rest have no number. Each crew member and each automation gets a launch desktop of its own.

## Differs

- **Restart:** a window keeps its profile when the daemon restarts. Launching the app opens the profile that any client used most recently, not necessarily the profile this window showed.
- **Outposts:** an outpost serves every profile, and each terminal on an outpost belongs to the profile that started that terminal. Removing an outpost closes its terminals in all profiles.
- **Worktrees:** a profile sees a worktree when one of its own sessions worked there, or when no session from any profile has worked there.
- **Harnesses:** when the user runs `/resume` inside an agent and picks a conversation from another profile, attn opens that conversation as a new session in the agent's own profile.
- **Settings:** when `vim_mode_enabled` is on, `j` and `k` also move the highlight in the profile switcher.
- **Keyboard:** `profile.switch` does nothing while the palette, the overview, the ledger, asks, the crew, a fullscreen Notebook, the shortcut editor, or What's new is open. In a popped-out tile's window, holding the keys of `profile.switch` steps through the profile switcher in the main window while the popped-out tile keeps keyboard focus. Releasing the keys switches profiles and brings the main window forward.
- **Accessibility:** the profile switcher keeps keyboard focus and names the highlighted profile as its active descendant, so VoiceOver reads each profile that the arrow keys reach.

## Traps

- To create a second profile for another feature's check, press `profile.switch`, press `n`, type a name, and press Enter. `./attn list` prints each profile's id, and a profile's row in the profile switcher is `profile-switcher.choose.<id>`.
- Delete each profile you create. While a second profile exists, commands from the shell refuse to run without `--profile`, so the next check fails for an unrelated reason.
- A new profile opens with the launcher. An extra Enter there can start an agent, and attn then refuses to delete the profile.
- You can delete a profile only when it has no live agents, crew members, automations, tiles, open seeds, or pending delegations. Planted, growing, and parked seeds all count as open, so harvest or wither each one first. Empty desktops and a Chief that was never set up do not block deletion.
- `bridge key` presses a shortcut without holding its modifiers, so the profile switcher stays open on the profile in the window. Use `bridge hold '{"mods":"..."}'` to hold the modifier keys.
- The order of profiles in the profile switcher changes each time you switch profiles. Press a row by its key instead of counting arrow presses.
- `wsctl` acts in the most recently used profile unless `WSCTL_PROFILE` or `--profile` gives the id of another profile.
- `./attn session list` without `--tree` reads only the most recently used profile and does not say so. Its `--profile` flag takes a profile id. If you pass a profile name instead, it reports that no sessions match.
- Known fault: words typed in the garden's search field stay there after a profile switch and filter the other profile's garden too. Clear the search field before you look for a seed.

## By hand

- **A popped-out tile:** pop a tile out on macOS or on a machine with a window manager, and focus that tile's window. Hold the keys of `profile.switch` using real keyboard input rather than `bridge`. The profile switcher steps through profiles in the main window. Pressing Escape closes the switcher without switching profiles, while releasing the keys switches profiles and focuses the main window. If you press `profile.switch` without holding its modifiers, the profile switcher opens in the main window and takes focus.
- **Resuming a conversation from another profile:** this check needs a signed-in Claude Code. Start a conversation in an agent in one profile, then close that agent. In a second profile, start an agent in the same folder, run `/resume`, and pick that conversation. `./attn session show` shows that the resumed session has a new id and belongs to the second profile, while the first session keeps its own id and profile.
- **An upgrade from before profiles:** this check needs a copy of a home created by a version of attn from before profiles existed, with more than nine desktops, a crew member, and an automation. Start the daemon on that copy. `./attn list` shows one profile, and the app shows every earlier desktop with its tiles.
