# Delegation

Delegation lets one agent start another on a piece of work, from any harness to any harness, and the new agent runs as a full session that you can open and steer. Every delegation has a seed that holds the assignment, the notes, and what you authorized. Your delegation roles say which harness and model fit each kind of work.

- **People:**
  - A delegate opens in a tile on its dispatcher's desktop, and nothing on your screen moves. The tile's header names the delegate's role, or reads "Agent chain" when the delegate has no role.
  - The agent chain is a card that lists the dispatcher, the agents the dispatcher started, and their delegates. Point at the role in a tile's header or at the chain button on a sidebar row to look at the chain. To move through the chain with the keyboard, press either control, press `session.details`, or pick "Show agent chain" in the palette.
  - `session.orchestrator` goes from a delegate to the session that started it.
  - On a seed's page, "Resume" brings back the agent that last worked on the seed, and "Handover" gives the seed to a new agent ([garden.md](garden.md)).
  - **Settings → Delegation** holds the delegation roles. **Settings → Skills** installs both attn-workflow (the skill that attn's own roles follow) and the Attn Stack (a set of skills that you type by name, such as `/a-discuss`).
  - In your own shell, you run `attn delegate` to start a delegate for a session or for yourself, `attn delegate roles` to read and change the roles, and `attn session list --tree` to see the agent chain.
- **Agents:** agents run `attn delegate`, or call the `delegate` tool, and choose among the roles that `attn delegate roles` prints. They hand a seed over with `attn delegate` or the `delegate` tool, and change what the user authorized with `attn seed authorization`. `attn session list --tree` prints the agent chain ([ledger.md](ledger.md)). `attn delegate status <request-id>`, or the `delegate_status` tool, reads a delegation back, and repeating a delegation with the same `--request-id` returns the first one instead of starting another.
- **Triggers:** when attn starts and when an available harness changes, attn updates the skills that it installed.

## Differs

- **Which checkout the delegate uses:** outside a Git repository, a folder alone is enough. Inside a Git repository, a delegation either reuses a checkout, makes a worktree with a new branch, or makes a worktree for an existing branch. Only a handover may use the checkout of the agent it replaces without asking to share that checkout.
- **Folder or repository:** a delegation names either a folder or a repository. When a delegation names a repository, attn uses a clone on the machine that runs the delegate, or clones the repository if no clone exists there.
- **Machines:** a delegate runs where the delegation says, or else where the routing of its agent chain says, or else where `delegation.routing` says, which is the dispatcher's own machine by default ([machines.md](machines.md)). The machine that runs the delegate checks the folder and the checkout. If attn cannot reach the chosen machine, attn refuses the delegation before accepting it. If the home restarts after accepting the delegation, the delegation waits for its outpost.
- **Harness, model, and effort:** a delegation that uses neither a role nor the fallback must name a model. A model is named by the exact ID that the harness lists, or `default`. attn refuses any other model, both when an agent delegates and when a role is saved. When a delegation overrides a role's harness or model, attn also drops the role's effort. A handover keeps the previous agent's priority, but not its harness or model.
- **Who sees the roles:** all profiles share one table of roles. Agents see a role only while both the table and the role are on and the role has a model. A role alternative that is turned off or has no condition is saved, but agents cannot choose it. The default choice cannot be turned off.
- **When a role changes:** changes to a role apply starting with the next delegation. A running delegate keeps the role it started with, and its tile keeps that role's name even after the role is deleted.
- **Attn's own roles:** attn's own roles arrive without a model. When you add them in Settings, attn asks whether one of attn's roles should replace a role of yours with a similar name, and leaves the roles table off if the table was off. By contrast, `attn delegate roles install` always adds attn's role beside yours and turns the table on.
- **What the user authorized:** a delegate's opening prompt includes your authorization, and a handover passes that authorization on. Only the seed's tender, the sessions above the tender, and the chief can change the authorization. When someone other than the tender changes it, attn types the change into the tender's conversation.
- **How long a call waits:** `attn delegate` waits for the delegate's first turn for at most 90 seconds. The `delegate` tool answers after at most 20 seconds and says how far the start has come. If 90 seconds pass without a first turn, attn writes a note on the seed that includes the delegate's screen.
- **When a delegation fails:** if the seed exists, attn writes the reason on the seed. Otherwise, attn sends a notice to the dispatcher's inbox. A seed created from a brief stays planted, so delegate that seed instead of passing the brief again when you retry.
- **Outposts:** an outpost receives attn-workflow and the Attn Stack from the home, and loses the Attn Stack when the Attn Stack is turned off or when the outpost is unpaired. While an outpost is unreachable, "Resume" stays dimmed on a seed whose agent ran there and says why.
- **Crew:** on a seed that a crew member tends or last worked on, "Resume" starts or shows that member. When the member is retired, the seed's page says so ([crew.md](crew.md)).
- **Bots:** a bot's own chat gets different instructions about starting workers, and a bot's worker gets none ([bots.md](bots.md)).
- **Keys in the agent chain:** when the agent chain card has keyboard focus, `S`, `P`, and `A` open the chosen agent's seed, pull request, or oldest ask. On a closed agent, `R` resumes the agent and `L` opens its row in the ledger. With `vim_mode_enabled` on, `h`, `j`, `k`, and `l` move through the chain instead, so `L` needs a click.
- **Accessibility:** when the agent chain card has keyboard focus, the card names the chosen agent as its active descendant.

## Traps

- After you press a sidebar row, the pointer stays on that row, and any row with an agent chain keeps its chain card open while the pointer is there. Pressing `session.details` then gives keyboard focus to that sidebar card instead of opening the card in the tile's header. Move the pointer away first.
- A single `bridge hover` right after a press can fail to open the agent chain card. Hover twice.
- While the agent chain card has keyboard focus, typing a letter can open a seed, a pull request, or an ask.
- attn refuses to delegate a seed that has no body, and says `a brief is required`.
- A seed has one tender at a time. Delegating a seed that an agent already tends fails without a handover, even when the dispatcher itself tends that seed. The refusal names another tender by its session id. When the dispatcher itself tends the seed, the refusal says to use `--handover`.
- The previous agent keeps running after a handover.
- A daemon stop does not fail a delegation. The delegation goes on after the restart with the same session, even when attn was making its worktree. attn still refuses a folder that does not carry its own lock.
- Every folder that the mock agent works in needs its own fixture. Committing a fixture to a repository also makes that fixture available in the repository's worktrees.
- A mock agent can be resumed only when its fixture sets `"resumable": true`.
- What a Codex delegate reads is recorded under `$ATTN_TOOL_HOME/.codex`, not beside the fixture.
- `projects_directory` defaults to your real `~/projects`. Before you delegate to a repository, point `projects_directory` at a folder of your own and use a host such as `example.invalid`.
- A named instance other than `dev` installs no skills, so "Add Attn roles", "Install attn-workflow", and their commands are refused. To drive those installs, start the daemon with `ATTN_AUTOMATION=1` and `ATTN_HARNESS_SKILL_SYNC=1` while `ATTN_TOOL_HOME` is set. The skills are then installed under `$ATTN_TOOL_HOME`.
- **Settings → Skills** lists the names of the Attn Stack even while the Attn Stack is off.

## By hand

- **An outpost:** this check needs a paired outpost ([outposts.md](outposts.md)). Delegate with the outpost as host. The delegate's tile opens on your desktop while its process runs on the outpost. Then cut the connection to the outpost. Another delegation to that outpost is refused at once, and "Resume" on the seed is dimmed and says why.
- **A clone:** ask first, because this check reaches GitHub. Delegate to a small public repository that no local folder holds. The delegation progress names the clone, and the delegate starts in that clone.
- **The real trust question:** start a real Claude Code or Codex delegate in a folder outside `projects_directory` that nobody has worked in. After 90 seconds, the note on the seed names the trust question. When you answer the question in the delegate's tile, the delegate reads its assignment. The automated check uses a stand-in that prints Claude Code's words.
- **A model's judgment:** ask a real agent with delegation roles for a plan and then for the work. A Pathfinder shows the plan and waits for your choice, even when your request already asked for the work, unless you said beforehand not to wait. For a design that is costly to reverse, an agent proposes several independent candidates and starts them only after you agree. A delegated Prototyper starts no candidates of its own.
