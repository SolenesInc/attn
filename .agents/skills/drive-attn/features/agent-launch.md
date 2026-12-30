# Agent launch

The launcher starts an agent or a shell in a terminal tile. You choose a folder and a harness, and attn places the tile beside the active tile on the current desktop. Reloading starts the agent again on the same conversation, and closing ends its session with a reason that the ledger keeps.

- **People:**
  - `session.new` opens the launcher and places the new tile beside the active tile, and `session.newHorizontal` opens the launcher and places the new tile below the active tile. You can also open the launcher with the title bar's New agent button, "New agent" in the palette, or "New" on Home. An empty desktop already shows the launcher in place, so `session.new` only moves keyboard focus to the launcher's field.
  - In your own shell, running `attn` in a folder goes to an agent already working there, or starts one.
  - "Reload this agent" in the palette and "Reload session" in the sidebar row's menu reload the agent. `session.close` and "Close session" in the sidebar row's menu close the agent.
  - When a launch fails, its tile stays open, names the step that failed and why, and offers Retry, Change…, Open terminal, and Close.
- **Agents:** agents run `attn agent reload` and `attn agent close`. They start other agents through delegation ([delegation.md](delegation.md)), and start a shell with `attn terminal open` ([terminals.md](terminals.md)).
  - `close-compact`: an agent on Claude Code or shared Codex can close itself with `--compact`. Once its turn ends, the harness compacts the conversation before the session closes, so the session later resumes from a summary. Putting a seed into a wait compacts and closes the session the same way ([garden.md](garden.md)).
- **Triggers:** a program that exits with 0 closes its session. With background tasks on, a model names a new session after its first prompt, unless someone already named the session.

## Differs

- **Where the launcher starts:** the launcher highlights the folder used last, so pressing Enter in an empty field starts in that folder. When you type a path, the launcher highlights no row, and pressing Enter starts in the folder you typed. On a repository, pressing Enter starts where the last start in that repository went, either a new worktree or the main checkout. Starting a terminal ignores that remembered choice and does not change it.
- `launcher-routed`: the launcher lists each repository once, no matter which machines hold it. Each start goes to a machine that has the chosen harness, and the list of places shows each machine's clones. You can pin a machine or type `<machine>:` before a name only while an outpost is attached ([outposts.md](outposts.md)). When you choose a folder or a clone on a machine that lacks a harness, the launcher strikes that harness out and describes it as "<harness> is not installed on <machine>", and pressing Enter with it chosen starts nothing.
- **Cloning:** a new clone goes beside your other clones from the same owner on the same Git host, or into `projects_directory` when you have none. Its clone URL uses the form that most of your clones from that Git host use.
- **YOLO:** the YOLO switch is locked for a harness that gives no choice. It stays off for a CLI harness without a YOLO mode, and on for a chat harness that never asks ([harnesses.md](harnesses.md)). An agent started with `attn` from a shell always starts without YOLO, no matter how the switch is set.
- **Bare `attn`:** running `attn` in a folder goes to an existing session, including a shell, only when that session is in the same folder, on the app's machine, and in the selected profile. When no default harness is chosen, `attn` opens the launcher for that folder.
- **Reload:** reloading keeps the agent's model, effort, and permission mode. An agent that has not yet taken its opening prompt gets that prompt again.
- **Who may reload and close:** an agent may reload or close itself and any agent below it in its delegation chain. The chief may reload or close every agent in its profile, and only the chief may reload all agents at once.
- **When attn refuses a close:** attn refuses to close the chief, a crew member, a bot chat, or the chat of a routine that still exists, no matter who asks ([crew.md](crew.md), [bots.md](bots.md)). An agent cannot close itself while it tends a growing seed with no wait, has unread mail that ends a wait, or has an open ask whose answer nobody would receive.
- **When a program exits:** after SIGHUP, SIGINT, or SIGTERM, the tile shows `[Session ended]` as its ending line, and after any other failure it shows `[Process exited with code <code>]`. When attn stops an agent, that agent keeps its tile even when it exits with 0.
- **Folder trust:** attn answers Claude Code's and Codex's question about trusting a folder when the folder is under `projects_directory`, in the profile's Notebook, or in a folder or repository where the profile had an earlier conversation. For Claude Code, attn saves that answer in Claude's own config.
- **Agent view:** attn turns off Claude Code's agent view because that view would take the conversation out of the tile. Claude Code started by hand in a shell keeps agent view.
- **Slow login shell:** after the daemon starts, launches wait up to 10 seconds for the login shell to finish so agents receive its environment variables. When the shell takes longer, attn starts agents without those variables and warns in Notifications.
- **Outposts:** while an agent's outpost is offline, attn refuses to reload or close that agent, unless the agent is already recoverable.
- **Profiles:** an agent belongs for life to the profile of the desktop where it started.
- **Linux:** in the list of places, the keys that pin a machine and make a clone the default also need Shift.
- **Keyboard:** the launcher's field keeps keyboard focus, and the keys shown beside the harnesses, Terminal, Note, Board, Browser page, and YOLO work from that field. Pressing Escape steps back one list, then clears the text, and then closes the dialog.
- **Accessibility:** the launcher's field names the highlighted row as its active descendant. The app announces each harness choice and each change to the YOLO switch.

## Traps

- A new instance has no default harness, so pressing Enter in the launcher starts nothing. Set `new_session_agent` first.
- `projects_directory` defaults to your real `~/projects`, and the launcher lists every repository inside that folder. Set `projects_directory` to a folder of your own before you type names.
- If you type the `owner/name` of a repository that no folder holds and press Enter, attn contacts the real GitHub with your own credentials. Use a host such as `example.invalid` instead.
- The launcher's element keys start with `new-session.` in the dialog and with `launcher.` on an empty desktop.
- In a repository's Where list, which Tab opens, typing a new name moves the highlight to "from main" automatically. Pressing Up from that row wraps to the last row.
- The app ignores a deep link that it has already handled, so give each bare `attn` call in the same folder a different label with `-s`.
- The keys on a failed launch work only while its tile has keyboard focus, and a tile that `wsctl` placed does not start focused. Press the tile's title first.
- A daemon restart drops a close that still waits for its compaction, so the agent stays open. Ask for the close again after the restart.
- A retried launch keeps showing the old failure until the new attempt begins, so wait for a later `started_at` in `wsctl list`.
- An agent can reload onto its conversation only if its harness kept that conversation. For the mock agent to keep a conversation, set `"resumable": true` in its fixture. To see that a new process started, change the fixture's `banner`.
- An agent that reloads or closes itself may never print the command's output. Read the result from another shell.
- Exiting a login shell can clear its final screen because the system's logout file for that shell may run `clear`, as Fedora's logout file does for zsh. Replace the shell with `exec` to see what a failing command printed.
- When Claude's config file does not exist, attn cannot save folder trust, and only the daemon log says so. A new tool home for the mock agent has no Claude config file.
- Working but wrong: the row's menu says "Reload session" where the palette says "Reload this agent". A stopped agent's preview in the shelf says to open its tile to resume, but the tile has no Resume.
- Known fault: when the app or daemon restarts, a stopped agent's tile loses its ending line and looks like an agent at its prompt. Typing in that tile does nothing, and Reload starts the agent again.
- Known fault: a launch requested while the login shell is still running shows no tile until that shell finishes.

## By hand

- **A clone that succeeds:** type the `owner/name` of a small public repository that no folder holds and press Enter. The tile shows "Cloning …", and then the agent starts in the new clone. Ask before running this check because it reaches GitHub.
- **Choosing a machine:** attach an outpost ([outposts.md](outposts.md)), install a harness only on that outpost, choose that harness in the launcher, and press Enter. The agent starts on the outpost. Then pin a machine in the list of places, and type `<machine>:<name>`.
- **A real compaction:** run a real Claude Code or shared Codex agent and have it close itself with `--compact`. The session stays open until the turn ends, and after a resume the agent knows only the summary. Because the mock agent answers the compact request at once and compacts nothing, the automated check proves only the close.
- **Bare `attn` that starts the app:** quit the app and run `attn -s <label>` in a new folder. The app starts with the agent in that folder. On Linux, running `attn instance register-scheme` first makes `xdg-open` do the same for the instance's deep links. On macOS, the system starts the app without the instance shell's environment and takes focus, so use a VM.
- **File → Close Pane on macOS:** because `bridge` cannot reach the menu bar, choose this menu item with the pointer in a VM. It does the same thing as `session.close`.
