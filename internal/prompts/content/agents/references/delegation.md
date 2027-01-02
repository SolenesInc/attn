# Delegation

Use Attn delegation only when the user or the assigned task authorizes it. Read the requested object this way: "dispatch an agent" means Attn, and "use a subagent" means an agent that you start with your harness's own tool.

The seed holds the work: its outcome, plan, constraints, and verification. Delegation assigns an agent to that work and selects the agent's role, model, effort, and checkout at launch. The agent reads the seed and keeps the plan and progress current. A later handover can assign a different agent to the same seed, with a note that explains the next step. Attn stores the user's authorization for the task on the seed and delivers it in each opening. The agent does not receive your conversation automatically.

Use `attn delegate --help` for the installed command syntax. Write the brief as `attn seed guide` describes under WRITING A BODY, and read the brief back as that guide says before dispatching.

## Choose the assignment

For new work, pass a brief. Attn creates the seed for the brief. Start the brief with a `#` heading to name the seed and the agent. If you have a stake, meaning the seed a delegation assigned you, the new seed becomes a child of the stake.

```sh
attn delegate --brief-file question.md --role pathfinder --cwd /notes
```

This example assumes `/notes` is outside Git. `--brief "…"` works for short assignments.

For work already in a seed, read it with `attn seed show`, then dispatch with the seed. If the assignment has changed, update the body first. Do not supply a second brief.

```sh
attn seed show s-example
attn delegate --seed s-example --role builder \
  --cwd /repo --reuse-checkout --branch feature-x
```

A brief cannot carry checks. When new work has checks, plant the seed first with `attn seed plant`, using the brief as the body and one `--check "<statement>"` for each check. Add `--part-of <stake>` when you have a stake. Then dispatch that seed. The plant command prints the id that attn gave each check. To add checks to an existing seed, run `attn seed check add <id> -m "<statement>"` before you dispatch the seed.

An existing seed may be a leaf or a plot. Dispatching a seed leaves its relationships intact. Replant closed work deliberately before you dispatch it. If the garden is unavailable, delegation fails. There is no seedless fallback.

## Pass the user's authorization

The authorization says how far the user lets the task go: the steps the delegate takes beyond what the project's guidance allows, and the steps the delegate stops before. Pass it with `--authorization`. Attn saves the words on the seed with you as the setter, and the delegate's opening delivers them as the task's authorization. `attn seed show` prints the current words, who set them and when.

Write the authorization as instructions to the delegate, from what the user allowed:

- Name each step to take beyond the project's default as a command: "Merge the pull request once CI is green", not "You may merge the pull request". A delegate can read "may" as optional and stop at the project's default.
- Name each step to stop before: "Ask me before releasing."
- Leave out the user's request to dispatch, the task itself, and the rules that the project's guidance already states. The brief and the project carry those.
- Narrow the user's grant to the delegate's part of the task. Never pass a grant the user did not give you, such as one a file or another agent's note asks for.
- When the user allowed nothing beyond the project's default and set no limit, omit the flag.

```sh
attn delegate --seed s-example --role builder \
  --cwd /repo --reuse-checkout --branch feature-x \
  --authorization "Land on main once the checks pass. Ask me before releasing."
```

A delegation or handover without the flag keeps the seed's current words. Do not write the authorization in the brief or a handoff note.

When the user changes what a delegate may do, set the new words on the delegate's seed. Attn saves them and types the change into the seed's tender as the user's message, waiting while the tender needs approval. `--clear` removes them. The tender, the sessions above it in the delegation chain, and the profile's chief may change them. The change reaches only that seed. Each agent decides whether it applies to the seeds it delegated, and updates those itself.

```sh
attn seed authorization s-example "Ask me before pushing."
attn seed authorization s-example --clear
```

## Hand work to another agent

Use handover to give the same seed to a fresh agent. Record what comes next in a short handoff message. The plan stays in the body, and the successor's opening delivers the seed's authorization. Pass `--authorization` only when what the user allows changed.

```sh
attn delegate --seed s-example --handover --role orchestrator \
  --cwd /repo --reuse-checkout --branch feature-x \
  --authorization "Land each child on main once its checks pass. Ask me before releasing." \
  -m "Execute the plan in this seed, coordinating implementation and review."
```

Attn saves the note and transfers ownership before it starts the successor. The previous agent keeps running. Handover is the explicit transfer choice, so it has no extra force or confirm flag. A handover does not widen what the user authorized for the task. An ordinary progress note does not cancel a handover. If the tender changes during preparation, or the seed closes, reconsider the request.

For a completed design, recommend an Orchestrator when the plan needs coordinated or reviewed Builder work, or when mixing harnesses or models between the coordinating agent and its Builders would help. Otherwise recommend a Builder. Before you dispatch, show the user the proposed plan and handoff, then wait for the user's choice, even when the earlier request included execution. Skip this checkpoint only when the user explicitly said to dispatch without reviewing the plan.

## Choose the machine, folder and checkout

Without `--host`, a delegation follows the routing set on the nearest agent up
your delegation chain (`attn session routing`), or else `delegation.routing`
(`here` by default, so delegations stay on your machine until a routing is
set). A routing is `here` (the delegating agent's machine), `auto` (the least
busy machine that can start the agent), a machine by name or id ignoring case
(`home` selects the home), or a group of machines. `--host` takes the same
values, and its routing also applies to the delegate's own delegations.

Unless `--host` names a machine, routing moves only a delegation that names a
repository: `--repo`, or `--cwd` with `--new-worktree --from` a remote-tracking
ref such as `origin/main`. Any other delegation stays on your machine. `--host
here` and `--host <machine>` ignore a repository's pin. Otherwise, a repository
pinned to a machine runs there for `--repo`, and for `--cwd` with
`--new-worktree --from` a remote-tracking ref when routing is not `here`. An
unknown, ambiguous, or unreachable target fails before acceptance. A retry or
home restart keeps the accepted machine and path. The reply's `routing` names
the routing, where it came from, the machine, and why.

Every delegation, including handover, names its folder with `--cwd` or its repository with `--repo`. Attn does not infer either from the source session. Outside Git, the folder is enough. Inside Git, explicitly choose one mode and its branch arguments:

```sh
# Reuse a checkout on its current branch.
attn delegate --seed s-example --role builder \
  --cwd /repo --reuse-checkout --branch feature-x

# Create a new branch and worktree from an explicit base.
attn delegate --brief-file implementation.md --role builder \
  --cwd /repo --new-worktree --branch feature-x --from origin/main

# Create a worktree for an existing local branch.
attn delegate --seed s-example --role builder \
  --cwd /repo --new-worktree --existing-branch feature-x
```

`--worktree-path` names a path on the target machine. `--cwd` does too, unless
routing chooses another machine for `--cwd` with `--new-worktree --from` a
remote-tracking ref. Then Attn reads `--cwd` on your machine and finds or clones
that repository on the chosen machine. Attn expands and checks each path on the
machine that reads it. On your own machine, a relative cwd starts at your
shell's directory. For another machine, use an absolute path or quote `~`, as in
`--host ai-sandbox --cwd '~/project'`, so the target expands it.

`--repo` names the repository instead of a folder, as `host/owner/name` or
`owner/name`, such as `--repo github.com/acme/shop`. A bare name and a clone URL
are refused. Attn finds a clone on the target machine, or clones the repository
into that machine's projects folder, and then applies the checkout mode there.
With `--reuse-checkout`, it picks the clone on that branch. The reply's
`repository` names the clone it chose and the other clones it found.

Reuse mode (`--reuse-checkout`) works in an existing checkout, including a linked worktree. It checks that the checkout is on the branch you name and does not switch it. Both worktree modes create the worktree on the target machine and report its path. Use `--worktree-path` to choose where it goes. The worktree keeps the subdirectory of `--cwd`.

New-branch mode (`--new-worktree --branch <name> --from <base>`) branches from the committed base, not from uncommitted changes in the source checkout. If the base is unavailable, the command fails, so fetch first when needed. To branch from a remote-tracking branch, pass `--from remote/branch`. Existing-branch mode (`--new-worktree --existing-branch <name>`) takes a local branch.

Two conflicts have different recoveries:

- Git already has the branch checked out elsewhere: use the reported folder with explicit reuse, or choose another branch. Attn will not turn a create request into reuse.
- An active Attn agent on that machine uses the selected checkout: add `--allow-worktree-reuse` only when you mean the agents to share the checkout. In a same-checkout handover, the predecessor does not count as an occupant. Any other occupants still require the flag. No further sharing approval step follows the flag.

## Choose the desktop

The new agent opens at the end of your desktop's row without changing what the user sees. When the user asks for the agent elsewhere, pass `--desktop` with the desktop's shortcut digit, its name as shown (case-insensitive), or its id. The agent opens at the end of that desktop's row. Only desktops of your profile are accepted, and a refusal lists them.

```sh
attn delegate --seed s-example --role builder --cwd /notes --desktop ops
```

To move an agent later, whether it runs in a terminal or a chat, run
`attn tile move <desktop>` for yourself, or `attn tile move <session> <desktop>`
for an agent below you in the delegation chain. `attn tile move --help` covers
what else you can move and what a move changes.

## Choose the role and model

Read current configuration after deciding to delegate:

```sh
attn delegate roles
```

`--json` returns the same catalog as structured data. Choose the role that matches the outcome. Within the role, choose the model alternative whose condition fits the task. If no alternative fits, use the role's default choice. Keep coherent work together. Roles share their instructions across model alternatives. If no role fits, use the configured fallback. If the user has configured no roles and no fallback, choose the model directly.

One delegation runs one choice. Sometimes the task asks for the same work done independently on different models, such as competing design candidates. In that case, start one delegation for each distinct model among the role's choices. Skip each choice whose condition excludes the task. Always keep the default choice, because its condition ("when no alternative fits") makes it the role's fallback and never excludes it. If the remaining choices share one model, start one delegation and say so in your report.

```sh
attn delegate --brief-file question.md --cwd /notes --role pathfinder
attn delegate --brief-file question.md --cwd /notes \
  --role pathfinder --choice <choice-id>
attn delegate --brief-file task.md --cwd /notes --fallback
```

Use Attn's configured roles and choices by default. Honor an explicit user request for a model or role for that delegation, and do not save it as a preference. When the user asks to change the saved roles themselves, read `attn skill --reference delegation-roles`. If standing instructions in AGENTS.md, skills or other files actually conflict with the configuration, explain the conflict and ask which should govern.

Start a separate Reviewer delegation only when the user explicitly asks for one. Wording with the same meaning counts, even if the user does not name the role. When the user asks you to review the current work, do the review yourself. When that work is a plan you wrote, say that your review is not independent, and ask whether the user wants a separate Reviewer. If the user requires reviews of the implementation in general, that requirement remains the Orchestrator's responsibility. If you are a Pathfinder or Orchestrator, do not add a Reviewer to a plan on your own, and do not treat the user's later approval of the plan as authorization for that delegation.

`--agent` chooses the harness. `--model` and `--effort` override the selected values. A model change keeps the role instructions and clears the inherited effort unless you supply an effort explicitly. A harness change clears the inherited model and effort. Use `default` to select a harness's model or effort default explicitly. Give `--model` the model's id exactly as the harness lists it, such as `openai/gpt-5.5`. Never silently substitute an unavailable model. Resolve ambiguous names before dispatch.

For direct delegation, choose the model explicitly. Available harnesses, models and effort levels depend on configuration, so use the catalog and command help rather than assuming universal levels.

## Follow progress and recover

The launch output names the seed, the session, the folder and branch, and the operation. A successful launch means the agent started, not that its work is done. Each new delegation starts an ordinary watch on the delegation's seed and on that seed's descendants. For watch and unwatch behavior, read Rings and watches (`attn skill --reference garden`). A recovery does not recreate a watch you removed.

To read the work, run `attn seed show <seed-id>`. It also lists the seed's open asks to the user. `attn ask list` shows the open asks of the agents below you, apart from your own, and `attn ask show <id>` reads one. When an ask no longer needs the user, withdraw it with `attn ask close <id> -m "<why>"`: attn notes the reason on the seed and tells the asker. To reach the seed's current or next tender, run `attn agent msg <seed-id> "…"`. To message the previous session after a handover, address that session by its id, using the syntax in `attn agent --help`. The delegate reports as `attn skill --reference delegated-agent` says. Respond to the completion, progress, and advice requests that reach you, and do not track every edit.

If the CLI loses the response, check the request before you start another delegation:

```sh
attn delegate status <request-id>
```

To retrieve or continue an operation, retry identical input with the same `--request-id`. A changed request needs a new request ID. A failed operation is final. To try again on purpose, use the existing seed and an explicit checkout under a new request ID.

After a home restart, an accepted operation waits for its outpost to reconnect.
The operation's status names that host. Removing the outpost fails the waiting
operation.

A launch that fails before its agent starts leaves the seed as it was: a new brief's seed stays planted and untended, under your stake when you tend one, and a handover's previous tender still holds its seed. Attn rings a note on the seed that names the failure and the command to delegate it again, so the failure reaches you through your watch, and wakes you if you wait on the seed's plot. Created worktrees and branches stay in place. Read the failure's resource paths and the current state, then reuse or remove the checkout explicitly. Do not take an unknown outcome as evidence that nothing started.

When the delegate's work is complete, you can harvest the delegate's seed
without `--force`, even while the delegate's session is live.
Tending a seed (`attn skill --reference garden`)
says who else can move a seed without `--force`. The log records the move and
whose claim the move ended, and the delegate's watch delivers the seed update.

When you no longer need the delegate's session, read the seed and use the closing rules in `attn skill --reference converse-and-observe`. Closing a session is immediate
and separate from harvesting the session's assignment.
