# Using Sigma

Sigma is a harness built into Attn. Its conversations live in a server. One
server per Sigma home serves Attn and `sigma exec`. If the server crashes, it
resumes the runs the crash interrupted.

Sigma is experimental. Turn on **Sigma** in **Settings → Experimental** to offer
it in the launcher, for delegations and in `attn delegate --agent sigma`. Turning
it off stops new Sigma sessions; the ones that are open keep working.

Attn runs the `sigma` that `attn settings set sigma_executable <path>` names,
else the one `ATTN_SIGMA_EXECUTABLE` names, else the `sigma` on your login
shell's PATH. When Attn finds none, Sigma shows as unavailable. Attn uses `SIGMA_HOME` from your login shell as the Sigma home, by
default `~/.sigma`. The bare `sigma` uses the same home, so Attn and your
terminal see the same conversations, sign-ins and config. Attn needs a Sigma
that speaks protocol 9. A Sigma server that started before you updated Sigma
may still speak an older one: Attn refuses it, with a message that names the
protocol it speaks and the server process to stop, and starts a new server once
that one has stopped.

Sigma used to be a plugin. If you installed the `sigma` plugin, close its
sessions and run `attn plugin uninstall sigma`: while it is installed, Attn
refuses its registration, because Attn has the harness of that name.

## How a session runs

- A Sigma session is a chat: it runs on the Sigma server with no terminal, and
  its tile is a chat tile. Attn starts a new session's conversation on the
  server, named after the session, in the session's folder, with the initial
  prompt, model, effort and YOLO setting that you chose at launch. The
  [chat tile](#the-chat-tile) shows the conversation; write to it there, or
  with annotations and messages. A session that Attn ran in a terminal before Sigma sessions became chats opens
  as a chat on the same conversation. When you write a model as
  `provider/model`, such as `openai/gpt-5.5`, you also pick the provider. With
  YOLO, the conversation starts with approvals `auto`: every call runs without
  asking you first.
- **With Auto-approve on, which is the default, every Sigma session runs every
  call without review.** Claude Code and Codex put a reviewer between the agent
  and its calls in that mode. Sigma has none, so Attn starts the conversation
  with approvals `auto`, as YOLO does. Turn off **Auto-approve**
  (`auto_approve_enabled`) to have Sigma ask you. An
  [automation](automations.md) run always starts this way, because it has
  nobody to ask.
- A new conversation starts with Attn's instructions, as other harnesses get
  them at launch. Sigma stores those instructions in the conversation, so a
  resumed or reloaded session keeps the instructions it started with, as a
  Claude Code session does.
- A delegation role that needs the attn-workflow skill installs it where Sigma
  finds skills: `skills` in the Sigma home, `skills` in `CLAUDE_CONFIG_DIR` (by
  default `~/.claude`), and `skills` in the folder of each Claude provider in
  Sigma's `config.toml`, from its `config_dir` or `env.CLAUDE_CONFIG_DIR`. Attn
  reads `config.toml` at each launch. A provider that names a relative folder
  stops the launch until you make the folder absolute; `config_dir` may start
  with `~/`.
- The model pickers list each provider the Sigma server has as a source, with
  its models beside it. A provider you are not signed in to says **Sign in**,
  or **Download** when its program is missing, lists no models, and sets up in
  the picker when you pick it; see [The chat tile](#the-chat-tile). After you
  sign in elsewhere, such as in Claude Code, press **Refresh** on Sigma's card
  in **Settings → Models** to list them. To list the models, Attn starts the
  server if none runs.
  Attn stops using the server when no Sigma session is open.
- Attn starts the Sigma server with `sigma serve` in a terminal of its own the
  first time a session needs the server, so the server keeps running through
  app and daemon restarts. If a server already serves the home, for example one
  your own `sigma` started, Attn uses that one.
- Attn holds one connection to the server while any Sigma session is open. When
  the last session closes, Attn closes the connection, and the server exits on
  its own once no client is left and no run is working.
- A Sigma session on an outpost runs on that outpost's own Sigma server, which
  the outpost starts and stops the same way. Its model list comes from that
  server. Install Sigma and sign in to its providers on the outpost. See
  [Using outposts](using-outposts.md#run-agents-on-an-outpost).

## The chat tile

A Sigma session's tile shows its conversation: what you wrote, the agent's
answers as they stream in, what it thought, each tool call with what it acted
on and how it stands, and notices such as a run that ended without an answer.
A command the chat left running reads "Running in the background", and "Ran in
the background" once it is over. A run that is over folds its calls into one
line, such as "Worked for 16s", with what they did. Under the rows, a line says
whether the conversation works or waits for you, and lists the approvals that
wait, its model and the tokens it spent.

Click the tile, then read it with the keyboard:

| Key | What it does |
| --- | --- |
| ↑ ↓ | Move to the previous or the next row, and from the newest row on into the background jobs |
| Enter or Space | Open the row: a folded run's calls, or a call's change and output |
| Home End | Go to the first row or the newest |
| Page Up, Page Down | Page through the conversation |
| Ctrl+Backspace (⌘⌫ on a Mac) | Stop the background job the keyboard is on |
| Escape | Let go of the row, of the job, or of the composer |

With vim keys on, `j`, `k`, `gg`, `G`, Ctrl-d and Ctrl-u work too.

Under the rows, the composer takes what you type once the tile holds the
keyboard (`i` with vim keys). Return sends it and Shift+Return breaks the line.
Words sent while the chat works reach the run at its next step. While a run
works, Escape stops it: what it said stays, and your words that still waited
for the run come back to the composer, ahead of what it holds, even when the
connection drops before the stop's answer. Words the chat refuses come back the
same way, and a notice says why. After a run that ended without an answer,
Ctrl+Return (⌘↩ on a Mac) runs the chat again.

When the chat asks about a call, a card shows above the composer and takes the
keyboard, unless you are writing in the composer: then Return still sends your
words, and Escape moves to the card. On the card, Return allows the call and
Escape denies it.

While a run waits on a command, **Background** shows beside **Stop**, and
Ctrl+B presses it. The command goes on as a background job, and the run goes on
without waiting for it; the agent gets the command's result as a report when it
ends. When nothing moved, a notice says why, for example that Claude Code
cannot move a running call.

A chat can leave work running after its run ends: a command in the background,
a subagent of its harness, or a worker with a task in flight. While it runs
any, they are listed above the composer, one line each, with who runs a job
when that is not Sigma itself. **Stop** on a line, or Ctrl+Backspace (⌘⌫) with
the keyboard on it, stops that job, and its call in the conversation then reads
"stopped". While the chat is idle, **Stop all** stops every job at once. Some
harnesses, such as agy, stop their jobs only that way: a notice says so when
you stop one alone.

Ctrl+Shift+M (⌘⇧M), or the model chip under the composer, opens the model
picker for the chat: the providers, the models of the one highlighted, and
the efforts of the model highlighted. Move with the arrows, change provider
with ⌘↑ and ⌘↓, and press Return to pick a model, or an effort for it. Type
to search every provider's models at once. Escape clears the search, then
closes the picker and gives the keyboard back to the composer. Attn remembers
your last pick in any Sigma chat: a chat you start without naming a model
starts on it, at the same effort.
Before your first pick, a new chat starts on Sigma's default model from
Settings → Agents, or with none set, on the model Sigma chooses. Crew members,
delegations and automations never start on your pick.

A provider that the chat's machine cannot run yet needs setup, and the picker
does it in place of the provider's models. A new chat whose provider is not
ready opens the picker on the provider's setup. When a provider signs you out
in the middle of a chat, its run ends saying so and the chat is kept; Send and
Continue then open the setup. The composer keeps your words: once you pick a
model, Return sends them. In the setup, Return takes the next step.

- A provider that signs in with a command, such as Claude, runs it in a
  terminal that fills the picker's pane, on the chat's machine, which the
  terminal's title bar names. Keys go to the terminal, except ←, which cancels
  the sign-in, Escape, which closes the picker, and ⌘↑ and ⌘↓, which change
  provider.
- A provider that signs in on a web page, such as ChatGPT or agy, opens the page
  in your browser, on the computer you run Attn on. The setup's field takes what
  the page gives you: the code it shows, or the address of a page that does not
  load at the end. **Open again** opens the page again, and **Copy link** copies
  it, to sign in from another computer. When the provider refuses what you
  pasted, the setup says why and the field takes the next paste. ← in the empty
  field cancels the sign-in.
- When the provider's program is not on the chat's machine and Sigma can fetch
  it, as it can agy, **Download** fetches it there, and **Cancel** stops the
  download. Then the provider signs in.

When a setup fails or is cancelled, it says why and offers **Try again**. Once
the provider is ready, the picker shows its models with the first one
highlighted. Closing the picker leaves a setup running, and opening it again
shows the same step; closing the chat's tile stops it. A setup started in a
picker outside a chat, such as Manage crew's, runs until it ends or you cancel
it with ←.

A tile shows the newest rows at once and reads older ones while you read; your
place holds as they arrive above it. When Attn loses its daemon or the
conversation's server, the tile keeps showing what it holds and says it is not
live.

## Crew, the Chief and settings

A crew member or the Chief can run on Sigma: run
`attn crew set <member> --agent sigma`, or in the native app pick Sigma in the
Chief's setup or under "Harness and model…". The member's orientation reaches
Sigma as the conversation's instructions. Sigma's tools reach any folder, so a
member's awareness folders need nothing more.

In the native app, **Settings → Agents** lists Sigma beside Claude Code and
Codex, with its executable, default model and default effort. Under them,
**Chat accounts** has a row for each of Sigma's providers on this machine and on
each outpost Attn reaches, named as Sigma names it, with the account it is
signed in to. **Sign out**, **Sign in** and, for a program that is not there,
**Download** are on the rows; signing in or downloading draws the provider's
setup under the row, the same as the picker's, with **Cancel** on the row while
a sign-in runs. Leaving Settings stops a sign-in started on a row that no chat
asks for. When
signing out leaves a provider signed in, the row says why: Claude Code signed in
by an Anthropic profile (`~/.config/anthropic`) or by a token in its
environment stays signed in, because `claude auth logout` does not clear them.
Attn downloads a missing program but never removes one. Sigma takes no
context cap, so its card has none and the palette offers no cap for a Sigma
session. The automation form offers Sigma. With harness logos on, a Sigma
session's row in the sidebar shows Sigma's mark.

## Subagents and workers

Two kinds of conversation can run under a session's conversation. A
**subagent** is one of Claude Code's own subagents, which Sigma hosts when it
runs Claude Code. It stays inside its parent's tree: Attn counts its spend,
files and pull requests toward the session that owns that tree, and its
approvals surface on that session.

A **worker** is an independent conversation that a Sigma agent starts with
`start_worker`. Each worker starts a tree of its own, so Attn opens it as its
own Sigma session titled by the worker's task, taking its profile, folder and
launch settings from the session that started it and opening its chat tile
beside it. A worker session tracks its own state, files, pull requests and spend from
zero, folds its own hosted subagents into itself, and answers `attn` CLI and
MCP calls as itself. Like any other session, it follows your
[attention queue](queue.md#quiet-notifications) rules, so its stops (including
runs its parent starts) and approval waits open a turn. If you close a worker
session and its worker runs again or calls Attn while an ancestor session is
open, Attn resumes it. A worker started under a conversation outside Attn stays
outside Attn. On an outpost, the outpost asks the home to open the worker
session with the outpost as its host (retrying once the bridge reconnects if
the outpost was offline).

## State

The session's state comes from the server:

- **working** while a run is active in the conversation or in any hosted
  subagent under it.
- **needs approval** while a call there waits for someone to allow it, a hosted
  subagent's call included. A worker reports on its own session instead.
- When the conversation's run ends with an answer, Attn reads the
  conversation's last message to tell **waiting** from **idle**, as Attn does
  for other harnesses.
- If a run fails, or has crashed the server three times in a row, Attn sets the
  session to **waiting** and shows the reason.
- If a run is interrupted, Attn sets the session to **idle**. An interrupt
  from another agent is the exception: its message starts the next run at
  once, and the session stays **working**.

If a run ends while Attn is down, Attn sets the session's state when Attn is
back. Attn uses what the server reports about how the conversation's last run
ended. A session that was already waiting or idle keeps its state through the
restart.

## What Attn reads from the conversation

Attn follows each open Sigma session's conversation on the server, so a session
whose tile is closed still reports:

- the session's title, from the first prompt you type, or for a conversation
  started outside Attn, from its first prompt;
- `attn session transcript` and the last reply in `attn agent peek`;
- the activity line, and the agent's replies you can select to annotate;
- usage and cost, from the totals Sigma keeps for each model across the
  conversation and its subagents, counting only what the session spent after it
  resumed a conversation;
- markdown files the agent or its subagents write or edit, in recent files, and
  the pull requests their `gh pr create` calls open, on the session;
- **working** while Sigma compacts the conversation.

Attn picks up where it left off after an Attn or Sigma server restart, and
counts nothing twice. Sigma has no tool that sends you a file, so a Sigma agent sends no
files to a tile.

## Background model calls

Sigma answers the model calls Attn makes in the background, as Claude Code and
Codex do. Sigma titles its own sessions and judges how their turns end. In
**Settings → Background agents**, a provider runs on Sigma while Sigma is on and
signed in to it. In Settings you can also choose Sigma for dictation, and
`attn model call` takes `"harness": "sigma"`. So a machine
with Sigma alone needs neither Claude Code nor Codex. Each call is one prompt
that Sigma answers on its server with no tools, and Sigma keeps nothing of it:
no conversation and no usage. Attn starts the server for a call if none runs.
While Sigma is off in **Settings → Experimental**, Attn offers it for none of
these choices, and its open sessions are still titled and judged by Sigma.

Unless you choose a model, a call uses the first light model of a provider
that can answer it, such as `claude/haiku` or `openai/gpt-6-luna`: one you are
signed in to, and not `agy`, whose models answer only in a conversation. When
Attn cannot read the server's list, the call goes to Sigma's default model,
and `attn model log` names the model that answered. Settings refuse a model
that cannot answer for the activity line, and its
picker shows it disabled.

## Messages

Annotations, messages from other agents and inbox notifications reach the
conversation as follow-ups through the server.
What you send arrives under your user name, and what Attn and other agents send
arrives from `attn`. An annotation sent while a run works reaches that run at
its next step, as a steer. An annotation never answers an approval. While the conversation's own run waits for your approval, the annotation waits
in Sigma until you answer. While only a hosted subagent waits, the conversation
is free: the annotation reaches its run at the next step, or starts a run if
the conversation's run had ended, and the subagent's approval stays open. A
worker has its own session, so messages and approvals go directly to it. Messages from other agents and inbox notifications wait for the run to
end, as they do for other harnesses, unless the agent sends with
`attn agent msg --steer`, which reaches the run at its next step, or
`--interrupt`, which stops the run and starts the next one with the message.
Once a run has lasted 20 minutes, inbox notifications reach it at its next step
too, as [Agents messaging each other](delegation.md#agents-messaging-each-other)
describes.
Whatever arrives while no run works starts one, unless you stopped the chat in
the last 5 minutes. A retried delivery is one follow-up.

When you stop a run with Escape, Attn holds its own messages for 5 minutes, so a
chat you stopped stays stopped while you decide what comes next. Messages from
other agents, inbox notifications and Attn's own messages wait until you send
the chat words or run it again with Ctrl+Return, and go to it after that run. If
you do neither within 5 minutes of the stop, Attn sends them to the chat then. A
message from another agent that was still waiting in Sigma when you stopped goes
back to the agent's inbox, unread, and arrives the same way.

## Closing and resuming

Closing a session interrupts its conversation's run, and its hosted subagents
with it, and closes the session into the ledger. Workers are sessions of their
own and keep running when their parent session closes; closing a worker session
interrupts that worker. Resume the session from the Sessions
ledger to open its conversation in a new tile. If the server is running and no
longer holds a conversation Attn has followed, Attn says so instead of offering
a resume.

An agent can compact its conversation just before it closes itself, as
[Waits](delegation.md#waits) describes. Attn waits for
the run to end, then asks Sigma to compact the conversation. When Sigma finds
nothing to compact, the session closes as if it had compacted.

A Sigma conversation belongs to the profile whose session holds it. Attn refuses
to resume the conversation in another profile while that session is open.

## Agents using Attn

Every command that a Sigma agent runs has `SIGMA_ROOT_CONVERSATION` set to the
root of its tree: the conversation you started for a root session and its
hosted subagents, or the worker's own conversation for a worker and its hosted
subagents. Attn finds (or adopts, for a worker) the session that holds that
conversation and runs the `attn` command as that session, as it does for other
harnesses.

A Sigma agent also gets Attn's tools, such as `attn_do`, as the MCP server
`attn`. Attn registers the server with the Sigma server each time it connects.
It names `attn` among each new conversation's MCP servers and appends the
intent map, the text that says which command serves each need, to
the conversation's instructions. Sigma sends the tree root conversation's id
with every tool call, so a call acts as the session holding that conversation:
a hosted subagent's call acts as its root session, and a worker's call acts as
the worker's own session. Attn gives the credential to the Sigma server alone:
Sigma's database never holds it.

Sigma lists a conversation's tools when the conversation starts and keeps the
list. A conversation started before Attn registered its server with the Sigma
server therefore has no Attn tools for its whole life, and new conversations
get them once the registration is in place.
Attn refuses the calls of a conversation no Attn session holds, such as one you
start with your own `sigma --mcp-server attn=…`.
