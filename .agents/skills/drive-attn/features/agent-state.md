# Agent state

Agent state shows what each agent is doing right now, so you can see at a glance which agents are working, which are waiting for you, and which are done. An agent's state is launching, working, waiting, needs approval, idle, recoverable, or unknown. attn decides an agent's state from what its harness and terminal report, and `attn state explain` shows what attn based that state on.

- **People:**
  - In the sidebar, each row's harness logo shows the agent's state, and a dot shows the state when logos are off. Hover over that mark on an unknown or recoverable agent to read why.
  - `session.goToDashboard` opens Home, which groups agents by state. Snoozed agents stand in a group of their own, and in attention queue flow so do the agents that are owed an attention turn.
  - `ui.actionMenu` opens the palette, where each agent's row shows what the agent needs.
  - **Settings → Background agents** holds the switch, the model, and the two refresh times for activity lines. An activity line says in a few words what an agent is doing.
- **Agents:** agents run `attn agent list`, `attn agent peek`, `attn state explain`, `attn activity`, and `attn activity clear`.
- **Triggers:**
  - attn updates an agent's state from harness hooks, the terminal's title, the terminal's program status, and the terminal's exit.
  - When an agent turn ends, a model reads the agent's last message and judges whether the agent is waiting for the user, parked until its own background work finishes, or done.
  - A model writes the activity lines while the user is at the computer.

## Differs

- **State labels:** the views label two of the states differently, as the table shows. For unknown, only Home differs: it says "Unknown / error".

  | Glossary | CLI and `wsctl` | Sidebar | Home | Palette |
  | --- | --- | --- | --- | --- |
  | waiting | `waiting_input` | waiting input | Waiting for input | waiting |
  | needs approval | `pending_approval` | pending approval | Pending approval | approval |

- **Palette:** the palette's label follows the attention turn rather than the agent state. A waiting agent shows as idle once its attention turn is settled, and an agent that is owed an attention turn shows as waiting in every state but needs approval. The palette labels the chief as chief, a snoozed agent as snoozed, and an agent on an unreachable machine as unreachable ([queue-flow.md](queue-flow.md)).
- **Failed chats:** the desktop app shows a chat resting on a failed run or pick as failed in the sidebar and in Home's Failed group, and the phone app shows it with a failed mark under Your turn ([chat-failures.md](chat-failures.md)). The CLI still prints the chat's `idle` or `waiting_input`.
- **Phone:** in Queue and chat headers on a phone, each chat shows its harness logo in the color of its state (offline, failed, needs approval, waiting, working, or idle). Bots keep their picture and status dot, and a thin line in the queue's tree shows an open circle.
- **Program status:** any program in a terminal can report its state with the `OSC 7501` escape sequence, and that report overrides the terminal title. A blocked program shows as needs approval, whether it is asking for permission, a sign-in, or an answer. In a shell, that report clears when the prompt returns.
- **Silent harness:** if a harness stops looking busy during a turn and never reports that the turn ended, the agent becomes idle after about a minute. If nothing reports at all for 90 seconds during a turn, or while work that the turn left behind still runs, the agent becomes unknown.
- **Background work:** an agent whose turn left commands or subagents running stays working until a model judges the turn, the work ends, or the harness reports that its prompt is idle. If the model judges that the agent is parked until that work finishes, that judgment keeps the agent working for 30 minutes, even when nothing reports. An agent that waits only for another agent or a reviewer, and has no such work of its own running, counts as done.
- **Harnesses:** Claude Code reports the end of a turn through attn's mod once no Stop hook keeps the turn going. A Claude Code session that was launched before the mod reported stops keeps its old hook, which also reports the stops that a Stop hook refuses, until the session is reloaded. Codex also reports through its app-server, a plugin harness reports through its adapter, and a chat reports through its runs.
- **Codex's reviewer:** when Codex reviews approvals itself, attn shows an approval only after that approval has stayed open for one minute.
- **Restart:** after a daemon restart, each agent's monitor starts again from the stored state and the terminal. After a machine restart, attn brings that machine's agents back at once, and those agents are recoverable until they are back. A shell stays recoverable until someone opens it.
- **Outposts:** each agent's monitor runs on the agent's own machine. While that machine is offline, the agent's row stays visible and reads offline, and attn refuses `attn agent peek`.
- **Profiles:** each view in the app shows the agents of one profile. If a session runs `attn agent peek` on an agent in another profile, attn answers that there is no such agent.
- **Crew:** `attn agent peek` accepts a crew member's name while that member is in session, and never starts a session for a crew member.
- **Activity lines:**
  - attn writes activity lines only while the user is using a computer that runs the app. The Home refresh time applies while Home is in sight. While the user is at the computer, `attn activity` reports watching when Home is in sight and present otherwise. Once the computer has had no input for `activity.presence_idle_seconds` or its screen is locked, `attn activity` reports away.
  - An agent whose conversation has not moved since its last line gets no new line.
  - Turning the activity switch off removes every activity line.
- **Idle cost:** state marks do not animate in any state.

## Traps

- The test instance refuses background model tasks, so no model judges a turn and no activity line is written, even when `attn activity` says on. Without those tasks, the mock agent decides the end state: a turn with a reply ends waiting, and a turn without a reply ends idle.
- To see the models at work, start the daemon with `ATTN_HEADLESS_TASKS=on` and a Claude stand-in, as the check does. That variable overrides the setting for background model tasks. Stop and start the daemon in one command, because after about a second the app starts a stopped daemon itself, and that daemon does not have the variable.
- Each mock agent turn lasts at least 1.5 seconds and repeats its busy title. Because those repeated busy titles immediately override a permission hook that arrives during the turn, either have the turn send `OSC 7501` or send the hook while the agent is at rest.
- The hidden hook commands take the terminal's id. `wsctl input` accepts either the terminal's id or the session's id, and counts as the user typing, so it opens and settles turns.
- `attn state explain` starts empty each time the daemon starts, so an agent that has reported nothing since then shows "No state observations recorded".
- If only a hook marked an agent as working, that agent becomes idle when the daemon restarts because its terminal title shows that the agent is at rest.
- A killed agent shows as idle rather than recoverable. An agent is recoverable when its terminal is gone and attn recorded no exit, as after its machine stopped ([agent-launch.md](agent-launch.md)).
- `scheduled` still appears as a state in the CLI and as a group on Home, but nothing sets it. An agent with a schedule still to run shows as idle.
- `attn agent peek` on a chat reports that the screen is unavailable, but still shows the last message.

## By hand

- **Recoverable:** stop and start a virtual machine that runs an instance with an agent and a shell ([instances.md](instances.md)). The agent works again on its own without you opening it. The shell's mark says "Session will be recovered when opened", and opening the shell starts a new shell.
- **Offline outpost:** with an agent running on an outpost, take the outpost offline as [outposts.md](outposts.md#by-hand) says. The agent's row reads offline, and attn refuses `attn agent peek` and names the machine.
- **Away:** set `activity.presence_idle_seconds` to 60 and leave the display alone. After a minute, `attn activity` changes from watching to away. Because `activity.presence_idle_seconds` cannot be cleared back to empty, set it back to 90, its default.
- **Stops that a goal refuses:** this check needs a real Claude Code against a fake API. The agent stays working while the goal refuses its stops, and `attn state explain` shows no `classifier` row until the goal is met or Claude Code gives up.
- **Codex's own reviewer:** this check needs a real Codex with its reviewer turned on. The agent stays working while the reviewer decides, and an approval that the reviewer leaves to the user shows after a minute.
