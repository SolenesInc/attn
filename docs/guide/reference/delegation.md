# Delegation

An agent can start another agent to work on something. The delegate is a full
session you can open and steer, in any harness.

If you are used to subagents, think of a delegation as a subagent that you can
inspect and steer, because the delegate is a full agent.

## Delegating

Ask any agent to delegate work to another agent. The delegate opens at the end of
the row on your agent's desktop, without taking your focus, or on whichever
desktop you ask for. A bot's worker opens on no desktop, even when you ask for one,
and is in no sidebar, queue or phone list. The bot's chat shows its workers in a
line under the message that started them, with the state of each. Press a worker in
the line, or Focus in [the ledger](sessions.md#the-ledger), to open it beside the
chat.

Attn records your agent chain. Cmd+Shift+Up (Ctrl+Alt+O on Linux)
takes you from a delegate back to the agent that started it. Cmd+I (Ctrl+Shift+I
on Linux) opens the whole chain of the agent you're on, or its pull requests when
it has no chain. Walk the chain with the arrow keys, press Enter to go to an
agent, and press Tab to switch between the chain and the agent's pull requests.
You can also point at an agent's sidebar row, at its tile's header, or at its id in
a terminal. The terminal keeps the keyboard while you point, and Cmd+I moves it
into what you see. When an agent in the middle of a chain closes while the agents
it started still work, the chain keeps it in its place, marked closed, so the agents
above and below it stay connected. Press Enter on it to resume it.

### The `attn delegate` command

Agents delegate with `attn delegate`, and you can run it yourself from a shell
inside Attn. Every delegation works on a seed in [the garden](#the-garden):
either a new seed made from a brief, or an existing seed.

```sh
attn delegate --brief "Find why the export times out" --role pathfinder \
  --cwd ~/src/shop --reuse-checkout --branch main
attn delegate --seed s-7k3f9m --role builder \
  --cwd ~/src/shop --new-worktree --branch fix-export --from origin/main
```

The flags you'll reach for most:

- `--brief TEXT` or `--brief-file PATH` plants a new seed for the work. `--seed
  ID` uses an existing seed instead. Pass exactly one of the three.
- `--cwd PATH` is the folder the delegate works in. Pass it or `--repo`.
- `--repo REPOSITORY` sets the repository instead of a folder, as
  `host/owner/name` or `owner/name`, such as `github.com/acme/shop`. Attn finds a
  clone on the target machine, or clones the repository into that machine's
  projects folder. The result says which clone it chose and which others it
  found. Attn refuses a bare name and a clone URL.
- `--host ROUTING` chooses where the delegate runs: `here`, `auto`, a machine,
  or a group of machines. That routing also applies to the delegate's own
  delegations. Without `--host`, a delegation follows its chain's routing or
  `delegation.routing` (`here` by default). See
  [Run agents on an outpost](using-outposts.md#run-agents-on-an-outpost).
- Inside a Git repository, also pick a checkout: `--reuse-checkout --branch NAME`
  works in the checkout that's already on that branch, `--new-worktree --branch
  NAME --from REF` makes a new branch and worktree, and `--new-worktree
  --existing-branch NAME` makes a worktree for a local branch you already have.
- `--role ID` uses one of your [delegation roles](#roles), and `--choice ID` uses
  one of the role's alternatives. `--fallback` uses "Anything else". Without
  `--role`, `--choice`, or `--fallback`, `--model` is required (`--model default`
  takes the harness default).
- `--agent NAME`, `--model` and `--effort` pick the harness and model for this
  one delegation, on top of a role or without one. `--model` takes the model's
  id as the harness lists it, such as `openrouter/deepseek-v4` for a plugin harness.
- `--chat` starts the delegate in a chat in place of a terminal, while
  `chat_agents_enabled` is on: `--agent claude --chat` is a chat on Claude
  Code, and `--chat` alone keeps the harness the delegation would pick. With
  neither `--agent` nor `--chat` and no role, the delegate runs on your
  agent's harness in the same kind of session, a terminal or a chat.
- `--desktop` opens the delegate on another desktop of your profile. Give the
  desktop's shortcut digit, name, or id.
- `--name` names the session. The default is the title of the brief or seed.
- `--priority` puts the delegate's turns first in your queue.
- `--authorization TEXT` says how far you let the task go: the steps the
  delegate takes beyond what the project's guidance allows, and the steps it
  stops before, such as "Land on main once the checks pass. Ask me before
  releasing." See [Authorization](#authorization).

`attn delegate --help` lists every flag, and `attn delegate roles` prints the
roles agents choose from.

### Authorization

A project's guidance, such as `AGENTS.md`, sets what an agent does without
asking. When you tell an agent that its delegate may go further, or must stop
earlier, the agent writes that as instructions to the delegate and passes them
with `--authorization`. Attn saves the words on the seed, with the agent that
set them, and puts them in the delegate's opening message as yours. The opening
also tells the delegate to take each step you allowed without asking again. A
handover keeps the words: the next agent's opening carries the seed's current
words without anyone passing them again. `attn seed show` prints them under the header, with
who set them and when.

Only the seed's tender, the sessions above the tender in the agent chain,
the chief or you can set or change them while the seed is claimed. Attn doesn't
check that the words are yours. The agent that sets them is responsible for them, and
the seed's log records who set what.

When you change your mind, change the words yourself on the seed's page in the
app, with Set, Change or Clear, or tell the agent, which sets them with `attn
seed authorization`. Attn types the change into the delegate's conversation as
your message, waiting while the delegate needs approval. Only the delegate's
own seed changes: each agent decides whether the change applies to the work it
delegated, and passes it on. The seed's page and `attn seed show` say whether
the last change was typed in and when.

## Steering a delegate

Open the delegate's tile and talk to the delegate, like any agent. When you're
done, close the delegate like any agent. Open a bot's worker from the bot's chat
or [the ledger](sessions.md#the-ledger) first.

A bot's worker closes by itself: some time after its seed is harvested or
withered, and only once the agent that started it, or the bot when that agent
has closed, has read the result. Its session waits in the ledger, and a message
from the bot opens it again with its conversation, without a tile. Attn keeps the
conversation of a worker that runs as a chat for 30 days after each close, or
until you remove the bot. Attn refuses a message to a worker whose conversation
is gone. Removing the bot closes all its workers.

The agent that delegated work gets updates as the delegate works, so the agent
can follow along. The agent can stop following with `attn seed unwatch`.

### Agents messaging each other

Agents can message each other with `attn agent msg`. For example, you can ask
the agent that started a delegate to send the delegate a message. The target
can be a session, a crew member, or a seed id. A seed id reaches whoever tends
that seed now, or whoever tends it next if nobody does yet. The message waits in the recipient's inbox, and Attn
lets the recipient know it's there. When the seed waits and its tender's
session is closed, the message resumes the tender, as [Waits](#waits)
describes.

A message to a working agent waits until its turn ends, unless the sender
chooses otherwise or the turn has run for 20 minutes. `--steer` puts the message into the running turn at the
agent's next step, and `--interrupt` stops the turn and starts the next one
with the message. Both reach Claude Code sessions with the Claude mod, shared
Codex sessions and chats on every harness. For other agents
the message waits for the turn to end, and the sender is told why.

A turn that has run for 20 minutes may not end soon, so Attn calls it in
overtime and stops holding mail for its end. Until the turn ends, the same
agents take Attn's notification that a message is in their inbox at their next
step, and the sender's result says so. For other agents, the message still
waits for the turn to end.

Every message starts with the sender's name and says that it is another agent,
so the recipient does not take it as your approval. When you ask an agent to
relay a message from you, such as approving a push to a delegate, it can send
the message with `--as-user`. The message then arrives without the agent's name,
as if you typed it, and a working agent gets it like a Quick Capture instead of
as mail held for its turn's end. `attn agent msg-status` records who sent it.

### Handing work to a fresh agent

A handover gives a seed, and the seed's claim, to a new agent. The agent handing
over the seed runs `attn delegate --seed <id> --handover -m "<what comes next>"`,
plus a role and a folder, as in any delegation. The note goes on the seed, and
the new agent's opening carries the seed's [authorization](#authorization). The
previous agent keeps running until you close it or it closes itself.

Handovers are how a Pathfinder passes an agreed plan to an Orchestrator or a
Builder: the plan stays in the seed, and the new agent reads it from there.

### Asks

Agents send you questions with `attn ask` instead of stopping to wait for you,
and tell you things that need no answer with `attn tell`. Both are listed in Asks.
Asks are on by default. Turn them off in **Settings → Agents and models → Asks**
(`asks_enabled`); agents keep the setting they launched with.

Cmd+Shift+R (Ctrl+Alt+R on Linux) opens Asks, which holds the window below
the title bar, where you answer them without opening the agent's terminal. It
opens on the ask of the agent on screen, or else on the ask it showed last, and
the list beside the ask holds the others. Escape or the same keys close it.
**Open agent** (`o`), an icon at the top of the ask beside **Copy ask** (`c`)
and **Snooze** (`s`), closes Asks and shows the agent that asked.

A shell command in an ask, a code block in `sh`, `bash`, `zsh`, `fish` or
`shell`, shows the machine and folder it runs in, and **Run** (`t` for the
first) under it, with what running it does: which shell runs it, and what the
agent hears. The agent writes the place's
[machine path](using-outposts.md#start-on-an-outpost-from-the-launcher) after
the block's language, as in ```` ```sh studio:~/shop ````; attn refuses an ask
whose shell block gives none. After the path the block may name its shell,
`shell=bash`, `shell=zsh` or `shell=fish`, which attn starts for it instead of
your login shell, `report=tail`, which sends the agent the command's last
lines too, and `file=<path>`, a file the command makes, relative to its folder
or from `~/`, which attn carries home for the agent once the command exits 0
(up to 64 MiB). **Run** opens the shell in a tab of the panel, runs the command at
once, and gives the shell the keyboard: Cmd+Shift+R (Ctrl+Alt+R on Linux) gives
it back to the question. In bash, zsh and fish, attn first checks the
command with the shell's own parser, and a command the shell refuses is typed
and not run. A command of several lines runs only in a shell that has bracketed
paste on, as zsh, fish and bash 5.1 or later do by default; in any other
shell, such as macOS's bash 3.2, it is typed one command per line and not run,
and you press Enter to run it. When the command's line ends, attn tells
the agent its exit status and how long it ran, or that nothing ran and why,
without your typing anything; the last lines it sends have what looks like a
secret replaced. Each run shows under its block once it ends, and your answer
lists them, and says which blocks you never ran. A command that waits for input
waits for you in its tab, and one that never ends reports nothing until you
answer. **Run** on a command whose shell is still open shows that shell and runs
nothing, whether you opened the shell on the desktop or on your phone. While a
command still runs, **Send** reads **Send and stop**, because the shell ends with
the answer, as it does when you close its tab.
**Move to desktop** keeps the shell: it moves to a tile beside the agent that
asked, or onto the desktop you are on, and stays after you answer. The phone
shows each command with **Copy**, the machine and folder it runs in, what
running it does and each run, and **Run**, which opens the shell full screen at
the phone's size and runs the command there.

Hold Cmd+L (Ctrl+Shift+L on Linux) in Asks to put a letter on every seed, agent,
file, link and command in the ask, also while a shell holds the keyboard. Keep
holding and press a letter: a file, a link or a command opens as a click on it
does, and a seed or an agent shows its card.

While asks are open, the asks button in the title bar is an accent pill with
their count. It pops when a new ask arrives and, by default, again every minute
while asks wait with the sheet closed. **Settings → Agents and models → Asks
button motion** turns the reminders or all motion off
(`asks_button_motion`), and **Remind every** sets how often it reminds
(`asks_button_remind_seconds`).

Attn types your answer into the agent's conversation as your message. When the ask is about a seed, the answer
goes to whoever tends that seed when you answer, and Attn adds the answer to the
seed as a note. The seed stays open until you answer, because Attn refuses an
agent's harvest while a question about the seed waits for you. When you harvest
the seed yourself, its asks with questions close. When anyone withers it, all its
open asks close.

When an agent only tells you something, its ask has no questions, and the button
reads **Dismiss** instead of **Send**. Press it, or Cmd+Enter (Ctrl+Enter on
Linux), to close the ask without writing anything. The agent gets no message and
does no work, and nothing you were told counts as approved. When you write a note
or attach a file, the button turns back into **Send** and the agent gets your
words like any answer. An agent can finish its seed while you have yet to read
what it told you, and the ask stays in your list until you dismiss it. For a day
after you dismiss one, it is listed with the asks you replied to (`r`), where you
can still send a follow-up.

Your answer can carry files. Paste a screenshot or a copied file with Cmd+V
(Ctrl+V on Linux) wherever the keyboard is in the sheet, drop files on the
sheet, or press **Attach file**. Text you paste into a field stays text, even
when the copy also holds an image, such as a spreadsheet cell. An agent
can also ask for a file with a file question, which holds its own **Attach
file** and takes files dropped on it. While Tab or a click has made a file
question active, a pasted file and a drop anywhere on the sheet go to that
question; otherwise they go to the note. Each file shows where
you attached it and uploads as you add it; its × takes it off. **Send** waits
for a file still uploading. The agent's copy of your answer lists each file with
the `attn agent attachment` command that saves it, under the question it
answers or after your note, and so does the seed's note. The phone app attaches
photos and files to file questions and your note too, through **Photo Library**,
**Take photo**, **Choose file** or **Paste photo**, and lists the names of the
files an answer carried. Against an older attn on your computer, it hides
**Attach** on your note and shows a file question as "Answer this in attn on
your computer."

An agent can read the open asks of the agents below it in its agent chain,
and the Chief can read every ask in its profile. `attn ask list` shows them
apart from the agent's own asks, `attn ask show <id>` prints one, and
`attn seed show` lists a seed's open asks. Such an agent can also withdraw one
with `attn ask close <id> -m "<why>"`, when the question no longer needs you.
Attn keeps the reason as a note on the ask's seed and tells the agent that
asked, so it does not wait for an answer. Only you answer asks.

When an ask has recommended answers for two or more questions, **Accept all
recommended** (or `a`) selects every one of them in the draft, so you can review
and change them before you send. Questions with no recommendation stay
unanswered. The phone app has the same button.

Once you pick a choice, **Add a condition** under the choices lets you qualify
it, such as "yes, but skip the Windows VM step". The agent reads the condition
right after your pick. The phone shows a condition you sent but cannot add one.

**Snooze** (or `s`) in Asks snoozes the agent that holds the ask, with the
queue's snooze choices, and **Wake** (or `s`) on a snoozed agent's ask wakes it.
[The queue page](queue.md) says what a snooze does to the agent's asks.

You can select any text of an ask, such as its subject, a paragraph, a question
or a choice, and copy it with Cmd+C (Ctrl+C on Linux). `c` copies the whole ask
as the markdown the agent wrote, with its id and the agent that asked.

One question of an ask is active: its number takes the accent colour, and only
its choices show their numbers. The keys 1–9 pick the choice with that number, and
the number after the last choice puts the cursor in **Other**. A pick leaves
its question active and the ask where it is. The Up and Down arrows move through the active question's controls in
the order they show: its choices, **Add a condition** or its field, and
**Other**. In a file question and in the note they move through each file's
remove button and **Attach file**. Space picks the choice you are on. In a text field the arrows
move the cursor. Tab and Shift+Tab move the active question through the
questions and your note, from inside an answer field too; from an open
condition field, Tab visits **Other** first. Past the note, Tab goes on through
the sheet's buttons. A click in a question makes it active. To quote part of an
ask in your note, select the text and press `q`, or click **Quote** above the
selection. The note gets the passage as `> ` lines.

Your note waits behind **Add a note** (or `n`) until you open it, write in it or
attach a file to it. An ask with no question shows its note open. **Keys** at the
bottom of the sheet, or `?`, lists every key the sheet takes.

## Roles

When making a delegation, the agent picks:

- A harness, such as Claude Code or Codex, and whether it runs in a terminal
  or a chat.
- A model.
- A reasoning effort level.
- A way of working.

In **Settings → Delegation**, you define delegation roles, each a combination of
those choices. Your roles together make up the delegation table. For each role
you set:

- When to choose this role. The agent reads this to pick a role, so describe
  the work the role fits and what it's not for.
- What it runs on: harness, model and effort, and, while chats are on, whether it
  starts in a terminal or a chat. Press Tab in the model picker to switch between
  **Terminal** and **Chat**, which also changes the harnesses and models you can pick.
- Its instructions: how it works and when it stops.

A role can have alternatives: another model for a condition you describe, such
as frontend work, or consequential work that needs a stronger model. "Anything
else" covers delegations no role fits. The switch at the top of **Settings →
Delegation** turns the whole table off, and then agents pick harness and model on
their own.

To stop using one alternative for a while, open it and choose **Turn off**, or run
`attn delegate roles disable <role>/<alternative>`. The alternative keeps its
name, model and condition. Agents aren't offered it and can't start it. To use it
again, choose **Turn on**, or run
`attn delegate roles enable <role>/<alternative>`. You can't turn off a role's
default. Turn off the whole role, or make another alternative the default first.

Attn bundles its own delegation roles. Add them with **Add Attn roles** in
**Settings → Delegation**, or with `attn delegate roles install`. Attn adds each role
without a model, and agents can't pick a role until it has one, so pick a model
for each role you want agents to use. Adding the
roles also installs the attn-workflow skill for your harnesses, and
`attn workflow install` installs the skill alone. The
bundled roles need the skill, so Attn refuses to start one on a plugin harness
that doesn't say where it finds skills. Any agent on your computer can use the skill,
although the skill is built for use inside Attn. To change how a bundled role works, use **Make
an editable copy**.

Agents can read and change the saved table for you with `attn delegate roles`
(`attn delegate roles --help` lists the commands), for example to add Attn's
roles or set a role's model.

### Attn's roles

- Pathfinder: investigates a question, explains how something works, or works
  with you toward a plan.
- Prototyper: builds options for a UI or the shape of an interface, so you can
  compare them and pick one.
- Orchestrator: executes an agreed plan. It starts Builders, reviews their work
  and verifies the result.
- Builder: implements an agreed change.
- Reviewer: reviews a plan before you dispatch it, or a change or a PR, only when
  you ask for one.

[Building with roles](../tutorials/building-with-roles.md) walks through a whole
change with them.

### Skills and the Attn Stack

**Settings → Skills** manages the skills Attn writes into your harnesses' skill folders (`~/.claude/skills`, `~/.agents/skills`):

- **`attn-workflow`**: holds Attn's processes and roles. Both Attn's bundled roles and the Attn Stack require it. Install it from **Settings → Skills** or with `attn workflow install`.
- **Attn Stack** (`attn_stack_enabled`, off by default): installs the `a-*` skills you type directly by name: `/a-*` in Claude Code (such as `/a-discuss`) and `$a-*` in Codex (such as `$a-discuss`). Requires `attn-workflow` first. Turning it off removes those skills from your harnesses' skill folders.

## Watching pull requests

An agent that opened or reviews a pull request runs `attn pr watch <url>` to
hear about it in its inbox. A watch sends:

- State changes: ready, changes requested, failed checks, merged and closed.
  These always reach the agent.
- Feedback: comments, review comments, review bodies and reopened review
  threads. By default, a watch skips the feedback your own account wrote.
- Monitoring outages that last 10 minutes. A shorter failure only shows the
  watch as delayed in `attn pr status`. A daemon restart starts the 10 minutes
  again, so an outage that ends before they pass can go unreported.

Agents post to GitHub with your account, so a comment from your account usually
comes from an agent. So that an agent doesn't hear about its own `gh pr comment`,
a watch skips the comments, replies and review bodies that the account attn uses
for that GitHub host wrote, on any pull request. Everyone else's reach the agent,
including those from the author of a pull request you review. On your own pull
request, a watch also skips reopened review threads that you started. GitHub
doesn't say who reopened a thread, so on someone else's pull request every
reopened thread reaches the agent. If you steer an agent by commenting from your
own account, turn on **Ring on my own PR comments** in **Settings → Agents and
models**, or run `attn settings set pull_requests.own_comments ring`. The setting
belongs to your profile and defaults to `quiet`. Attn doesn't replay the comments
that a watch skipped before you switched to `ring`.

Watches survive restarts, and Attn doesn't notify the agent again about an
observation that hasn't changed. Feedback already on the PR at the first check
is the baseline. Changing the mode keeps that baseline. If you unwatch and then
watch again, the new watch starts a new baseline.

| Mode | Ready when |
|---|---|
| `green` (default) | The PR is open, not a draft, and GitHub reports it `CLEAN` or `HAS_HOOKS`. |
| `codex` | `green`, plus the Codex app's 👍 and no 👀 after a 30-second settling window. Reactions are best effort, since GitHub doesn't tie them to a commit. |
| `formal-review` | GitHub's overall approval. `--reviewer <login>` requires that reviewer's current verdict instead. |

Apart from the conditions in the table, comments, threads, requested changes
and failed checks are updates the agent hears about. None of them adds a
condition for ready. A watch never changes anything on GitHub and never grants
permission to merge.

`attn pr status` lists the watches, and `attn pr unwatch <url>` stops a watch and
clears the watch's unread notifications. Closing the session keeps its watches,
and their updates wait in its inbox until the session is resumed; with
`--session <id>`, `attn pr ls`, `attn pr status` and `attn pr unwatch` still
reach a closed session's watches. Closing or merging the PR ends the watch. So does GitHub answering that it cannot find the PR on every check for 10
minutes, for example after its repository is deleted or attn's account loses
access: the agent gets a last update that says so, and Attn records the PR as
closed. A shorter not-found, such as GitHub's brief delay after `gh pr create`,
is an outage. Network failures, server
errors and rate limits are outages, and the watch keeps going. For a script or a terminal that should block until the PR is ready, use
`attn pr wait-ready <pr> --repo <owner/repo> --mode <mode>`. The command's
`--help` explains reviewers, baselines, resuming, and exit codes.

### Watching a pull request on a seed

To watch a pull request for a seed instead of for the session, run
`attn pr watch <url> --seed <id>`. The watch belongs to the seed, so it outlives
the session that created it. Each update goes to whoever tends the seed when the
update arrives, the way [a message to a seed id](#agents-messaging-each-other)
does. A handover therefore moves the watch to the new tender, and nobody has to
watch again. `attn pr watch` refuses a seed that doesn't exist or is closed.

`attn pr unwatch`, `attn pr ls` and `attn pr status` take `--seed <id>` too, and
then act on the seed's watches. Without `--seed`, they act on the session's own
watch, including one it holds as a crew member or the Chief. Each watch reports
readiness and health in its own mode, so two seeds can watch one pull request in
different modes. `attn seed watch` is a different watch: it follows the seed's
own moves.

Harvesting or withering the seed stops its watches and clears their unread
updates. A seed whose work continues after the merge, such as following a
deploy, must not use `attn seed harvest --when-merged`. That command harvests
the seed at the merge, which stops its watches and ends its work.

## The garden

The garden is Attn's work tracker, and every delegation works on a seed in the
garden. A seed is a ticket, like one in Jira or Linear, kept inside Attn. If you
know [beads](https://github.com/steveyegge/beads), the garden works much like
beads.

Seeds can contain other seeds at any depth. You can delegate each seed to an
agent, or one agent can work across several seeds.

A seed with other seeds is called a plot. Agents tend a seed to take it,
harvest it to complete it, wither it to drop it, and park it to put it on hold.

Cmd+Shift+T (Ctrl+Alt+G on Linux) opens the garden, with every seed and where it
stands. While a browser tile has the keyboard, Cmd+Shift+T reopens a closed tab
instead.

Agents work the garden with `attn seed`: `plant`, `tend`, `park`, `harvest`,
`wither`, `replant`, `note`, `show` and `ls` are the everyday verbs.
`attn seed --help` lists them all, and `attn seed guide` explains how agents
write seeds and plots.

### Beds, lenses and pulses

A bed groups your seeds, for example one bed per project. To create a bed, open
the garden, press **+** beside **Beds**, name the bed, and list the
repositories that belong to it. From then on, new seeds planted from those
repositories land in that bed automatically. A seed inside a plot always stays
in its plot's bed. To move a seed to another bed, select the seed and press B.
Seeds without a bed sit in **Unassigned**, and seeds planted by automations
have their own **Automations** group. From a terminal, `attn seed bed` lists
and manages beds.

When you open the garden, the list starts on the **Now** lens so you see active
work first instead of every open seed. Three lenses control which open seeds
the list shows:

| Lens | Shows |
|---|---|
| **Now** | Seeds waiting on you (such as an approval or open ask), and seeds held by a live agent or waiting to resume |
| **Triage** | Parked seeds, in-progress seeds whose agent closed without a wait, and seeds without a bed once you have created a bed |
| **All** | Every open seed in the selected bed |

If **Now** or **Triage** is empty while other seeds are open, the list tells
you how many are open and offers **Show all open**. When you open the garden in
its side drawer instead of fullscreen, a single button switches between **Now**
and **All**.

A pulse is a one-line status that says where a seed stands right now, such as
`Tests pass, waiting on review`. An agent updates the pulse with
`attn seed pulse`, and you see it in the list, on the board, and on the seed's
page.

### Waits

An agent that waits on a time, a pull request, the seeds under its own, a seed
that blocks its own, or another agent sets a wait on its seed instead of keeping
its session open:

```sh
attn seed wait s-7k3f9m --in 6h --pr https://github.com/owner/repo/pull/123 -m "Review is pending on #123. When it is approved, merge (approved by the user up front), then follow the deploy."
attn seed wait s-7k3f9m --at 2026-12-05T09:00:00+01:00 --seed-closes s-3jq0n8 -m "Review s-3jq0n8's report, then dispatch the next child."
```

A wait has a note that says what to do next and a deadline: `--in` a duration
from now, or `--at` a date and time. Every wait has a deadline, so no wait
lasts forever. `attn seed wait` closes the agent's session, and `--stay` keeps
it open. A seed holds one wait, and a new one replaces it. Only a growing seed
that someone tends can wait, because the wait wakes its tender. The tender sets
the wait from its own session. The agents above the tender in its delegation
chain, the Chief and you can also set, wake or clear it, and then no session closes.

The wait ends at its deadline, or earlier on any of these:

- a seed given with `--seed-closes` is harvested or withered
- an update from a pull request given with `--pr`, such as failed checks, a
  review or the merge
- a message to the seed's id (`attn agent msg <seed-id>`)
- your answer to an ask about the seed, or the ask's default falling due
- the withdrawal of one of the agent's asks, when the seed it is about closes
- your answers to a surface the agent opened
- the supervisor's check on one of the agent's delegates
- an update from any other pull request watch on the seed (`attn pr watch <url> --seed <id>`)
- news about the seed itself or one of its direct children, such as a move, its
  unblock, or a note sent with `--ring`

`--pr` watches the pull request for the seed, as `attn pr watch <url> --seed <id>`
does, and moves the agent's own watch on that pull request to the seed. So the
watch outlives the agent's closed session, and a state that already holds when
the agent waits, such as checks that already failed, wakes it too.

Other updates, such as notes, check reports and moves further down the plot,
wait in the seed's mailbox until the agent wakes. Attn checks deadlines once a
minute, so a wake can come up to a minute late. A deadline that passes while
Attn is stopped wakes the agent once Attn is back.

When the wait ends, Attn wakes the seed's tender wherever it is. An open
session gets what ended the wait in its inbox. A closed session resumes as
itself, with the note and what ended the wait. A crew member that tends the
seed gets a new session. At the deadline, the agent also learns which seeds
given with `--seed-closes` did not close. Your answer reaches the agent after
the note, as a prompt of its own in your words.

The wait ends for good when the agent reads what woke it. If the session closes
before then, the wait stays open and the same mail resumes the agent again.
Attn tries each piece of mail at most 3 times, and the limit below still
applies. The wait also ends early when someone runs `attn seed wait <id> --wake-now`,
which wakes the tender now with the wait's note, when someone runs
`attn seed wait <id> --clear`, which wakes nobody, and when the seed is parked,
harvested, withered or gets a new tender. Closing a session does not end its wait, so a session you closed
yourself comes back when its wait ends. To keep an agent closed, clear its wait,
or park or wither its seed. A closed session whose seed has no wait stays
closed, and its mail waits for the next tender. A bot's worker is the exception:
a message from the bot opens it again.

An agent that waits on you asks with `attn ask` and ends its turn. Its session
stays open so you can find it, talk to it, and run commands in its terminal. To
keep that session reachable, Attn refuses a wait that would close a session
while the session has an open ask with a question about a seed, or any open ask
about no seed (questions and `attn tell` alike). If you tell an agent to close
while it has an open ask about its seed, the agent sets the wait with `--stay`
and then closes itself, and your answer ends the wait and resumes the agent.
Attn refuses that self-close when your answer would reach no agent, such as when
the ask is about no seed or when **Resume closed agents** (below) is off. When
Attn refuses, the agent stays open until you answer.

Attn also refuses a wait that would close a session while the agent tends
another growing seed that has no open wait, because closing would leave the
second seed untended. For example, if one agent tends two seeds and tries to
wait on the first, Attn refuses until the agent finishes or parks the second
seed, or sets the first wait with `--stay` and lets the second wait close the
session.

Attn refuses a wait that it already knows cannot wake the agent, and says how
to fix it: the agent's closed session has no conversation to resume, its
worktree is gone or its outpost is unreachable, or a retired crew member tends
the seed. When one of these happens after the wait was set, or no watch sends
a pull request in the wait to the seed, the wait shows as wake at risk, with the reason. Attn sends no notification for it.

`attn seed show` prints a seed's open wait, or its last wait and how that
ended. `attn seed ls --waiting` lists the seeds with an open wait. Each row
shows the note, the deadline and the seeds it waits on, the pull requests the
seed watches with their readiness, why Attn can't resume the agent when it
is blocked, and why a wake is at risk.

`attn session list --tree` keeps a closed agent whose seed waits under the
agent that delegated to it, with the state `waiting`. Its seed column says
what it waits for: "resume blocked", "wake at risk", or the pull requests and
seeds it waits on and "until" its deadline.

```
Default (profile-b156a44b-2749-4a0f-9302-f6874ff272be)
SESSION                AGENT   STATE    TURN  SEED
ag-3fk8wq  dispatcher  claude  idle     owed  -
└─ ag-dj08wn  merger   claude  waiting  -     merger · PR #123, until 16:50
```

The **Waiting** section of **Sessions** on Home lists every open wait, soonest
deadline first: the agent that waits and the note's first line, the seed, the
seeds and pull requests it waits on, how the wake reaches the agent, and how
long until the deadline. A wait whose wake is at risk says why.
**Wake now** ends the wait at once and wakes the agent with its note, as the
deadline would. **Cancel** clears the wait and wakes nobody, as `--clear` does.
A wait whose resume is blocked offers **Resume here**, which resumes the agent
where it worked, and **Hand over**, which opens the seed with a handover to a
new agent. A wait leaves the list when it ends; `attn seed show` says how it
ended.

A resumed agent ends its turn by waiting again, by harvesting the seed, by
asking you with `attn ask`, or by reporting. Like any agent that stops, it is
owed a turn in your queue.

**Resume closed agents** in **Settings → Agents and models → Waiting seeds**
decides whether Attn resumes a closed agent when its wait ends. The choice
belongs to your profile and is on by default. Off, or
`attn settings set garden.tender_resume off`, stops every resume: what ended
the wait stays in the seed's mailbox, and the wait stays open. A crew member
that tends the seed gets a session either way.

A resumed agent takes its mail the same way as an agent that never closed.

When a session can compact, `attn seed wait` shrinks the conversation before
closing the session, just as `attn agent close --self --compact` does. Attn
waits for the agent's turn to end, asks the harness to compact the conversation,
and then closes the session so the next run resumes from the shorter history.
Background work the agent left running, such as a shell or a monitor, does not
hold the close.

Attn cancels the close and keeps the session open if any of these happen before
the compact finishes:

- the agent reads what ends its wait, which ends the wait itself
- unread mail arrives that would end the wait (such as a message to the seed or
  your answer to an ask about the seed)
- the agent has an open ask whose answer no agent would receive, such as an ask
  about no seed or about a seed that cannot resume
- the agent tends a growing seed that has no open wait

In the last three cases, Attn leaves a notice in the agent's inbox explaining
why the session stayed open.

Typing in the agent's terminal does not stop the close. Notes you send to the
session from the app or a phone while the compact runs do not stop the close
either: Attn does not deliver them and tells you that the session is closing. If
the compact fails, the session still closes once the turn ends, and its close
reason says the compact did not run. Restarting the daemon on the machine that
runs the session cancels a close that is still waiting on its compact, so the
session stays open. If the home is unreachable when the compact finishes on an
outpost, the session closes once the link returns.

[Harnesses](harnesses.md) lists which harnesses can compact, and where. A
session whose harness can't compact closes without compacting, and
`attn agent close --self --compact` refuses it, saying why. Compacting does not
help a crew member: mail starts a new session from its latest letter, and Attn
refuses to close a crew member's session, so `attn seed wait` leaves it open.

Attn resumes the tender of one seed at most 48 times in 24 hours, and the count
restarts when the daemon restarts. Sessions started for a crew member's seed by
mail to the seed count against the seed's 48. When the tender's worktree is
gone, Attn first puts it back where it can, as [Why can't I resume a closed
session?](sessions.md#details) describes. If putting the worktree back fails,
for example because the disk is full or an outpost stops answering, Attn adds a
note to the seed with the reason, once for each new reason, and tries again
every five minutes until it works. Each piece of mail gets 3 tries, five minutes
apart. Attn uses up a try when resuming the session fails, when it can't check
the session's folder, or when the worktree's machine says the worktree can't
come back. When Attn can't resume the tender, it adds a note to the seed that
gives the reason and the mail, and shows you a critical notification that opens
the seed. The reasons include a worktree Attn can't put back, a checkout that
was only partly put back, a conversation that is gone, a session whose harness
channel doesn't connect after the resume, a failure that outlasts those 3 tries,
and the limit of 48. The mail stays unread, and the wait stays open.

### Why the garden uses a gardening metaphor

Every verb and noun in the garden maps to a term in a classic work tracker such
as Linear or Jira. Many of us have to work with such trackers, and we want to
keep agents from mistaking Attn seeds for Linear or Jira tickets. That is the
reason for the metaphor. If you tell an agent to harvest its seed, the agent
never moves your Linear ticket to done by mistake.

## Details

<details>
<summary>Does a delegated Claude ask me to trust its folder?</summary>

Only in a folder Attn doesn't know you trust. [Sessions](sessions.md) lists the folders Attn knows, under "Does an agent ask me to trust its folder?". Attn records Claude's trust on the machine that runs the delegate.

In any other folder, Claude asks. The session waits for you, and the agent that delegated hears about it after 90 seconds. Answer the question once and the folder is known from then on. A launch that never got past the question doesn't count.
</details>

<details>
<summary>What happens to a delegate when the agent that started it closes?</summary>

The delegate keeps running with its seed, and you can still open, steer, and close the delegate. The delegate's chain shows the closed agent at the top as unavailable, and Cmd+Shift+Up (Ctrl+Alt+O on Linux) does nothing from the delegate. When a crew member started the delegate, the member's current session takes the delegator's place, so the chain and the jump lead to the member's new session.
</details>

<details>
<summary>How does the agent that started a delegate hear how it's going?</summary>

Through the garden. For each new delegation, Attn starts a watch on the delegate's seed. The watch covers every seed under that seed, including seeds planted later. The agent that delegated hears when any of those seeds moves, when a note on any of them is marked to ring, and when blocked work among them becomes ready. Plain notes do not notify the agent, and an agent never hears about its own moves. Attn merges several updates on one seed into one update until the agent reads it. `attn seed unwatch <id>` removes a watch. Restarting or resuming the delegation does not bring a removed watch back, but `attn seed watch <id>` does.
</details>

<details>
<summary>Does a delegate see my conversation with the agent that started it?</summary>

No. The delegate's first prompt gives the delegate's seed and tells the delegate to read the seed with `attn seed show`. The prompt then adds the role's name and instructions, or your Anything else instructions if you wrote any. The delegating agent writes the brief in the seed, so the seed must hold anything the delegate needs from your conversation.
</details>

<details>
<summary>How does an agent pick a role, and what if no role fits?</summary>

The agent reads your table with `attn delegate roles`. The command lists only the roles that are on and have a default model, without the alternatives you turned off. The agent picks the role whose "When to choose this role" text fits the work.

Within that role, the agent takes the alternative whose condition fits, and otherwise the default. An alternative without a condition is never picked.

When no role fits, the agent uses Anything else. When Anything else has no model, or the whole table is off, the agent picks the harness and model itself.

A role or model you ask for applies to that one delegation, because the table guides agents and does not bind them. Table changes apply from the next delegation. Running delegates keep the settings they started with.
</details>

<details>
<summary>What does "Add Attn roles" install, and what happens to the roles I already have?</summary>

It adds the Attn roles your table doesn't have yet, each without a model, as [Roles](#roles) describes. It also installs the attn-workflow skill for each harness you have, in `~/.claude/skills/attn-workflow` (Claude Code), `~/.agents/skills/attn-workflow` (Codex) and the folders a plugin harness lists. From then on Attn keeps those folders matching its own copy, so Attn replaces or removes anything you change or add inside them. Your own roles stay. When the name of one of your roles starts with an Attn role's name, Attn asks whether to add the Attn role beside yours or replace yours (replacing keeps your row's models and whether the role is on). `attn delegate roles install` doesn't ask. The command adds each missing Attn role beside yours, as `builder-2` when one of your roles already has the id `builder`.
</details>

<details>
<summary>Do Attn's roles change when Attn updates, and what does an editable copy change?</summary>

Attn maintains the text of its own roles and updates the text with releases, while the models and alternatives you set stay yours. **Make an editable copy** adds a custom role right below the original, named like the original with "(custom)" at the end, starting from the current text, models, alternatives, and whether the role is on. Attn never changes the copy after that. The original stays in your table, so turn off or delete the original if the copy should replace it.
</details>

<details>
<summary>What happens to a delegate's seed when the delegate closes?</summary>

It depends on who closes the delegate, and whether the seed has an open [wait](#waits).

When a seed is growing (in progress) with no open wait:

- **You close the delegate.** The seed stays growing and still lists the closed session, but any agent can take or delegate it without `--force`. If you resume the closed session first, the seed stays with that session. When it is a bot's worker, Attn tells the agent that started it, which is the bot or another of its workers. If that other worker is closed too and has no open wait, Attn tells nobody.
- **Another agent closes the delegate.** Attn parks the seed so another agent can pick it up, and adds a note saying who closed the delegate and why.
- **The delegate tries to close itself.** Attn refuses. The delegate must first harvest, park, or wither the seed, or set a wait on it.

If a seed has an open wait, it stays with the closed session no matter who closed the delegate, and the end of the wait resumes that session. When an agent closes the delegate, Attn also notes who closed the session and why on the waiting seed.
</details>

<details>
<summary>Can an agent close the delegates it started?</summary>

Yes. An agent can close itself and any agent below it in its agent chain, delegates of delegates included. The Chief can close any agent in its profile. Attn refuses any other agent. When a crew member started the delegate, the member's later sessions can close it too. Each close by an agent needs a reason of up to 400 characters, and the ledger shows the reason on the closed session.
</details>

<details>
<summary>What do the seed states mean, and who can move a seed?</summary>

A planted seed is open and nobody tends it. A seed is growing while an agent or crew member tends it. A parked seed is on hold and has no tender. A harvested seed (done, with a summary of what got done) and a withered seed (dropped) stay closed until someone replants them. The garden board shows planted, growing, parked and closed seeds as Ready, In progress, Parked and Closed. Any agent can move a seed with `attn seed`. To take a seed that another agent tends, an agent needs `--force`, unless the agent taking it sits above the tender in the agent chain or is the profile's Chief. In the garden, you can park, harvest, wither or replant any seed, even one an agent tends.
</details>

<details>
<summary>Can a delegate run on a different harness, or in another profile?</summary>

Any harness can delegate to any other (see [Harnesses](harnesses.md)), so a Claude Code agent can hand work to Codex, or to a harness a plugin adds, and back. Without a role or a chosen harness, the delegate runs on the same harness as the agent that started it. A delegation from a shell must pick a role or a harness. A delegation stays in the profile of the agent that started it, so the delegate opens on one of that profile's desktops and a seed from another profile is refused. Your delegation roles are one table shared by every profile.
</details>
