# Building with roles

Take one change from idea to delivery with Attn's roles: plan it with a
Pathfinder, and let an Orchestrator and its Builders deliver it.

Attn comes bundled with its own opinionated workflow: attn-workflow. Think of
[superpowers](https://github.com/obra/superpowers) or
[Matt Pocock's skills](https://github.com/mattpocock/skills), but tightly
integrated into Attn.

attn-workflow is designed to be the best process to create software or
infrastructure with agents. Use it as is, or ask your agents to customize the
delegation roles to your own needs. Attn keeps the attn-workflow skill itself up
to date, so change the roles, not the skill's files.

You can also use attn-workflow without delegations: ask the agent you're talking
with to work as a Pathfinder, and it takes the role in the current conversation.

To start a process by name instead, turn on the Attn Stack in
**Settings → Skills**. The Attn Stack needs the attn-workflow skill but no
roles: **Install attn-workflow** on that page, or `attn workflow install`,
installs it alone. Then type `/a-discuss` in Claude Code or `$a-discuss` in
Codex, followed by your request. The page lists every skill in the Attn Stack,
what it does, and how to type it.

When you return to a session after a pause, type `/a-catchup` in Claude Code or
`$a-catchup` in Codex. It summarizes what changed since your last message,
checks whether the work is stale, and puts every waiting decision in an ask. To
watch what changed as a short subtitled video beside the ask instead, type
`/a-catchup-video` in Claude Code or `$a-catchup-video` in Codex.

At the end of a session, type `/a-reflect` in Claude Code or `$a-reflect` in
Codex. It proposes a change for each lesson the session taught, and changes
nothing until you approve.

## Before you start

Open **Settings → Delegation** and click **Add Attn roles**, or run
`attn delegate roles install`. Either action adds the five roles and installs
the attn-workflow skill. An agent in any role reads the skill to learn how to work.
See [delegation](../reference/delegation.md#roles) for what each role is.

The roles arrive without a model, and
[agents can't pick a role until it has one](../reference/delegation.md#roles).
Pick a harness and model for each role you want to use, in the **Runs on** column. You can also ask any agent to set them for you.

## Plan with a Pathfinder

Ask the agent you're talking with to delegate a Pathfinder on your idea, or to
work as one itself. Delegating gives the Pathfinder its own session, next to
the agent that started it.

The Pathfinder reads the code first, and then interviews you about the idea. As
the idea takes shape, the Pathfinder works through the open decisions with you
in short rounds, at most three questions at a time, each with a recommendation.

When something is risky or not clearly known, such as how a library behaves or
what a refactor would cost, the Pathfinder suggests a spike: a quick throwaway
build to find out. When a choice is easier to make by comparing options, such as
a screen or the shape of an interface, the Pathfinder suggests a Prototyper to build them
side by side. When the choice is costly to reverse and the Prototyper role has
more than one model, the Pathfinder can instead suggest one independent
candidate per model.

When the interview ends, the Pathfinder puts the plan in the garden: one seed
for a single task, or a plot with a child per piece of work. The plan says which pieces
become which pull requests (or landings, in a repository that pushes straight to
its main branch). Before building starts, the Pathfinder tells you how it
understood the work and what it assumed, so you can correct the Pathfinder. It
then waits for you to choose between adjusting the plan and dispatching it.

## Hand it off

Tell the Pathfinder to dispatch work on the plan. It recommends an Orchestrator
when the work needs coordinating or reviewing, or a single Builder when the work
doesn't, and hands the seed over.

The Orchestrator starts a Builder for each piece, each on its own seed. A
Builder often runs on a cheaper model, though not always, so check your
delegation roles. When a Builder meets something unexpected, it brings the
problem to the Orchestrator instead of working around it.

## Follow along

You don't need to watch every step. The Orchestrator answers Builders'
questions, reviews each Builder's work itself, and brings you anything that
changes what you agreed. You may need to adjust your project's autonomy
settings, and your local skills, so the Orchestrator can move on its own.

When the Orchestrator has questions, it sends you an ask and keeps working on
everything else. Cmd+Shift+R (Ctrl+Alt+R on Linux) opens Asks to
answer the ask. If you turned Asks off in **Settings → Agents and models**, it
waits for you like any agent instead. You can still open any Builder and talk to it at any
time. Cmd+I (Ctrl+Shift+I on Linux) shows everyone in the chain of the agent you're on.

## Ship it

Agents deliver the way your project's AGENTS.md or CLAUDE.md says. When you
tell an agent to go further, such as merging once CI is green, or to stop
earlier, such as asking you before a release, the agent does that for the
task. Set up your
project's AGENTS.md or CLAUDE.md, and your local skills, to allow as much
autonomy and verification as possible to ensure quality.
