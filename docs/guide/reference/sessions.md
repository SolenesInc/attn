# Sessions

A session is Attn's record of one conversation with an agent. Attn keeps every
session, live and closed, so you can always find an agent again and bring it
back.

## Opening an agent

Cmd+N (Ctrl+Shift+N on Linux), or **New** at the top of the sidebar, opens the
launcher: pick a harness or **Terminal** on the left, type a repository or a
path, and press **Enter**. Cmd+T (Ctrl+Shift+T on Linux) opens it with
**Terminal** picked. An empty desktop shows the launcher in place of its tiles.

Attn runs Claude Code, Codex and OpenCode, and other harnesses through plugins.
See [Harnesses](harnesses.md) for what each harness supports, and
[Writing a harness plugin](writing-harness-plugins.md) to add one. You get each
harness as its makers built it, and you can still use its bare CLI whenever you
want.

- While `chat_agents_enabled` is on, a switch over the harnesses chooses between
  **CLI** and **Chat**, and lists the harnesses that run that way. Option+C
  (Alt+C on Linux) flips it. **Launcher starts** in **Settings → Chat** picks
  which one the launcher opens on, or leaves only one.
- **YOLO** controls whether the agent runs commands without asking. A chat
  starts on YOLO when it is on and on Accept edits when it is off, and you can
  change its permission mode in the chat. The switch is locked where the harness
  gives you no choice.
- Each repository appears once across all your machines, with its `owner/name`
  and no machine name. Folders outside a repository show no machine either. When
  two machines have the same folder path, the list shows one row and **Enter**
  starts on the machine where it was used last.
- Type to search your repositories and recent folders, type `owner/name` (or
  `host/owner/name`) to clone a repository no machine has, or start with `~` or
  `/` to browse folders. Use **↑** and **↓** to move through the list.
- **Enter** starts on the selected row. On a repository, a one-machine home
  starts there, cloning the repository first if it is not on disk. With an
  outpost added, **Enter** starts on the repository's pinned machine, or follows
  `delegation.routing` when it is set to a machine or a group. For a group, or when
  `delegation.routing` is `here` or `auto`, **Enter** picks the least busy
  reachable machine that offers the harness. If the chosen machine has no clone,
  Attn clones the repository there first, so **Enter** can start in a fresh
  clone without unpushed commits or uncommitted changes from elsewhere. Pin the
  repository to a machine if you want **Enter** to always start there. See
  [Run agents on an outpost](using-outposts.md#run-agents-on-an-outpost).
- **→** or **Tab** on a repository opens its places: **Auto**, each clone under
  its machine, and **clone here** on a machine without one. Press **→** on a
  clone to open its worktree choices, where you type to name a new worktree or
  pick the main checkout or an existing worktree.
- In a repository's places, **Cmd+D** (**Ctrl+Shift+D** on Linux) sets or clears
  the selected clone as that machine's default clone. With an outpost added,
  **Cmd+P** (**Ctrl+Shift+P** on Linux) pins or unpins the repository to the
  selected machine.
- When you browse folders for an agent, **Tab** on a repository folder or a
  typed repository path opens its worktree choices directly. **Tab** on any
  other folder or machine row puts its machine path in the field.
- **Cmd+Enter** (**Ctrl+Enter** on Linux) opens a terminal at the selected place
  instead of starting an agent.
- **Esc** goes back a step, or closes the launcher.

The first time the launcher opens, a card over the field lists its moves,
including the keys that switch the harness. **Got it** or **×** puts it away for
good, and the footer then shows **? tips**. `?` in an empty field, or **Launcher
tips** in the command palette, brings it back, and `?` in an empty field hides
it again.

**Enter** closes the launcher, and the new agent's tile takes its place at once.
The tile shows each step of the start, such as cloning the repository, making
the worktree, and running its hooks, then becomes the agent's terminal. If a
start fails, the tile stays and says which step failed and why:

- **Retry** (Enter) runs the start again from the failed step.
- **Change…** (C) opens the launcher on the same start. Keep the place and pick
  another harness, and the same start goes on with it from the failed step, in
  the worktree it already made. Pick another place, and a new start takes over.
- **Open terminal** (T) opens a shell beside the tile, in the start's worktree or
  folder, so you can look into the failure and then retry.
- **Close** (Esc) drops the start. When the start made a worktree on this
  machine, **Close** removes it with everything its hooks wrote there, unless a
  terminal runs in it. The tile says which before you close it.

Opening a pull request in a worktree from Home follows the same rule, so it can
also start on another machine. Attn finds a clone by its remotes, whatever its
folder is called, or clones the repository when that machine has none. When the
pull request's branch is already checked out on that machine, the agent starts
in that checkout.

With an outpost added, the same launcher starts agents on any machine. [Start on
an outpost from the launcher](using-outposts.md#start-on-an-outpost-from-the-launcher)
covers machine paths and what happens when a machine is unreachable.

With the Board on, **Board** in the left pane opens or makes a board
([The Board](desktops.md#the-board)).

### Open or make a note

Press Cmd+Option+N (Ctrl+Alt+Shift+N on Linux) to open or make a note in your
profile's Notebook.

The list starts with **New note** and **Open the Notebook**, which opens an editor
tile beside your agents. Below them are the notes you used recently, the last one
first. Type to search every note by the words in its name, and press Enter to
open the best match. To make a note with the title you typed, choose **New note** above the
matches. When no note matches, Enter makes it.

To go straight to a new note, choose **Note** in the launcher (Cmd+N, then
Option+N; Ctrl+Shift+N, then Alt+N on Linux), type a title if you want one, and
press Enter. When a note already has that name, Enter opens it instead.
Cmd+N (Ctrl+Shift+N on Linux) inside the Notebook starts there too. The command
palette has both as **Open a note** and **New note**.

Attn names the note after its title, such as `writing-inbox/launch-post.md` for
"Launch post", with the title as its heading. A new note never replaces another:
when the name is taken in that folder, it gets a number, such as
`launch-post-2.md`. The note opens in a markdown tile beside the agent you
were on. The caret waits under the heading, and the tile binds annotations to
that agent ([In a Notebook note](annotations.md#in-a-notebook-note)).

The chip before the field shows the folder the note goes in, `writing-inbox/` at
first. Tab and Shift+Tab move to the next Notebook folder, and the launcher starts
in the last folder you chose.

## Worktrees

Worktrees let many agents work on the same codebase in parallel without
interfering with each other: each agent gets its own isolated checkout.

Attn creates worktrees for your agents and cleans up idle ones automatically on
every machine, whether or not their branch is merged. By default, Attn removes a
worktree after 7 idle days, or after 3 idle days when free disk space is low.
Before removing a worktree, Attn records its path, branch, and commit in the
repository's local Git. The branch stays, and resuming a session recreates the
worktree at the same path. Worktrees with unfinished changes stay by default.
The FAQ "Why is Attn keeping my worktree?" lists what else keeps a worktree on
disk.

You can see and manage your worktrees in the ledger's Worktrees tab, and keep
one forever from there.

![The ledger's Worktrees tab lists each worktree with its branch and why it's still around, and every row has a Keep button](../images/ledger-worktrees.png)

## The terminal

- Cmd+F (Ctrl+Shift+F on Linux) searches the whole scrollback.
- Agents like Claude Code track the mouse, so a plain drag goes to the agent.
  Hold Option (Alt on Linux) while you drag to select text instead.
- Drop a file on a terminal, or paste a copied one, to give it to the agent. Attn
  types the file's path, and you press Enter. When the agent runs on another
  machine, Attn first copies the file there, up to 2 GiB, and shows its progress
  on the tile. A picture you paste goes to that machine the same way.
- When an agent copies text for you, Attn honors the terminal's OSC 52
  clipboard sequence and puts the text on your clipboard, even from a remote machine.
- Cmd-click (Ctrl-click on Linux) a path or URL to open it. A `.md` file opens
  in a markdown tile next to the agent, and an `attn://artifact/…` link opens
  the artifact as a link in an ask does.
- To open clicked text files in a terminal editor such as `nvim` instead of an
  editor tile, turn on **Run editor in a terminal** in **Settings → Files and
  locations** ([Opening files and editors](desktops.md#opening-files-and-editors)).
- On macOS, Cmd-Shift-click a web link to open it in Attn's browser tile, next to
  the agent. A desktop has one browser tile, so the next link opens in the same tile.
- Attn knows the ids of your agents and seeds, and your seeds' slugs, such as
  `seed-slug-links`. In a terminal it underlines them, and in a live agent's short
  id, its role's icon stands in place of `ag-`. Selecting the id still
  copies its text as printed, `ag-` included. Markdown tiles, seeds, crew
  letters, chats and asks link
  the same ids and slugs — in prose, and in chats, seeds, reviews and asks when
  an inline code span holds nothing else. Everywhere, a slug links only when it
  has two words or more, and a slug two seeds share stays plain text.
- Point at an id to see its card. Cmd-click (Ctrl-click on Linux) it to open a
  live agent, or a seed in a tile. For a closed agent, the click moves the
  keyboard into its card, where you can resume the agent or find it in the
  ledger. In an ask, a seed's link shows the seed beside the question and shows
  no card.
- Click an id in a terminal to copy its short form. Click the role's icon, or the
  words of a link to an agent or a seed, to open it. Right-click either one for
  **Copy ID** and **Open agent** or **Open seed**.
- Outside a terminal, click an id to copy it. An agent's id is copied in its
  short form, `ag-` and six characters. Click the mark before an id, or a link
  that names the agent or seed in words, to open it. Right-click either to choose
  **Copy ID**, or **Open agent** or **Open seed**. In a document you are editing,
  a click places the cursor.
- Hold Cmd+L (Ctrl+Shift+L on Linux) to put a letter on each of those ids, in
  terminals and in markdown. Keep holding and press the letter to open its card
  with the keyboard in it: Enter opens the agent or the seed, or resumes a closed
  agent, and Escape returns to where you were. Press L again while you hold Cmd
  (Ctrl+Shift on Linux), and the letters copy the ids instead. Press it once more
  to switch back. Let go to hide the letters.
  Settings → Appearance → Id Labels picks how they look: each id lit up with a
  list of what the ids stand for, or each name in place of its id. In Asks, an ask's
  files, links and commands get letters too.
- If your shell marks commands (fish does by default), click a command's output
  to select the whole block. Cmd+C (Ctrl+Shift+C on Linux) copies the command
  and its output. Cmd+Shift+C (Ctrl+Alt+C on Linux) copies only the command.
  Right-click a block to choose Copy output, Filter block output, or a scroll to
  the block's top or bottom.

## Chats

### Writing a message

Press Shift+Enter for a new line and Enter to send. The desktop composer
grows up to eight lines, counting wrapped text. In a short tile it starts
scrolling sooner. Scroll inside the draft to edit earlier lines.

- **Lists.** At the start of a line, type `-`, `*` or `+` and a space for
  bullets, or `1.` or `1)` and a space for numbers. You can do this in front
  of words you already wrote. Shift+Enter continues the list. Press it on an
  empty item to end the list.
- **Headings and quotes.** Start a line with one to six `#` signs or a `>`,
  then a space.
- **Dividers.** Type `---`, `***` or `___` on its own line and press
  Space, Shift+Enter or Enter. The cursor moves below the divider.

When a run stops or fails before the agent reads your message, or going back
fails, any unread message of yours leaves the chat and comes back to the
message box, with its pictures. If you typed something since, the returned
message goes before it. Send it again when you are ready.

### Failures and stops

When a run fails, a card in the chat says what went wrong, with buttons for any
fix that applies (such as choosing another model, signing in, connecting,
compacting, or installing) and **Details** when the error is folded. When the
card scrolls out of sight, a bar above the message box shows the same failure.
Dismiss it with **×** or Esc to fold the card into a one-line row that still
opens to the error when details are available.

A press that did not work (such as sending, stopping, continuing, compacting,
going back, attaching a file, or answering an approval), or a model, effort, or
permission-mode choice that fails after it is accepted, shows a bar above the
message box.

A chat resting on a failed run shows as failed in the sidebar and in Home's
**Failed** group until you dismiss it, send a new message, or compact a full
conversation. A chat resting on a failed model, effort, or permission-mode
choice shows as failed until you dismiss it or make a newer choice.

While a turn is stopping, the status line counts up with **Stopping**. After you
stop a turn, **Continue** lets the agent go on. After a failed run, send a
message instead.

### Usage limits

Beside its context meter, a Claude Code, Codex or OpenCode Go chat shows a column
for each usage limit of your plan, the shortest period first. The fill is how much
of the limit is left. The line across it is how much time is left until the reset.
A fill below the line means that the limit runs out before the reset if you go on
at this pace. The fill turns yellow when 70% is used and red at 90%.

Point at the columns to read them in words: how much is left and when each limit
resets. Once a tenth of a period has passed, the card also says whether a limit
that is partly used lasts until the reset at this pace, or when it runs out. To
keep the card open, click the columns, or reach them with Tab and press Space.
Escape closes it.

All chats that use the same plan on one machine show the same numbers. attn asks
for them when a chat opens, at most every five minutes. It asks Claude Code and
OpenCode Go again after a turn, while Codex reports each change itself. A column
goes once its period is over, until attn hears of the next one. You see none when
you use an API key, when Go does not pay for the chat's model, or in chats of
other harnesses.

### Chat settings

Configure chat defaults and compaction in **Settings → Chat** (shown while **Chat agents**, `chat_agents_enabled`, is on):

- **Autocompact idle Claude chats** (`chat_idle_compaction`): on by default.
  When a Claude chat of 200,000 tokens or more sits idle, Attn has Claude
  summarize it 2 minutes before Claude's cached copy expires, so your next
  message does not resend the whole chat uncached. Earlier messages stay
  visible, while Claude continues from the summary. It skips chats with a
  waiting message, approval, or background task.

### Bots that write to each other

A bot can ask another of your bots for something, or tell it something. You see
the exchange as one line in both chats. The line says what came last, such as
"Asked Ledger" and then "Ledger answered", with the start of that message. Press
it to read every message in place, and press it again to fold them. While the
other bot needs something from you, the line shows a pink **?**. Press it to go
to the question.

The line does not count as an unread message and sends no notification. What the
answer means for you, the bot tells you in its own words.

### Branches

You can go on from any earlier message of a chat, except in the chat of a bot or
of its routine, which has no branches. The turns you leave stay in the chat as a
branch of their own, and the agent knows only the branch you go on in.

- **Edit a message.** Rest the pointer on a message you sent and choose
  **Edit**, or press Esc twice in the composer to edit your last one. Sending it
  begins a new branch. The arrows on the message step between its versions.
- **See every branch.** The tree button at the right end of the chat's header
  shows your messages by branch. Once a chat has more than one branch, Esc twice
  opens the tree too. Pick a message to read it, and send from there to go on.
- **Take something along.** Where the agent can write one, **Add a summary**
  tells it what happened in the turns you leave.
- **Take the files back.** Your files stay as they are unless you choose
  **Restore**, which returns them to how they were at that message when you
  send. This needs a Git checkout that no other agent works in.

Codex and agy drop the turns you leave, so you can read such a branch but not go
on in it. The panel over the composer says why. The phone app has the same tree
and the same choices.

## Durability

Restarting the app doesn't interrupt your agents. Restarting the daemon doesn't
either. After your machine reboots, Attn restarts each agent on its desktop with the
conversation resumed. Work in progress stops with the reboot, so each agent
waits at its prompt and is owed a turn. A shell stays marked recoverable until
you open it.

## The ledger

Cmd+Shift+L (Ctrl+Alt+L on Linux), or the Ledger icon at the top of the
sidebar, opens the ledger: every session, live and closed, plus the worktrees
and conversations they used, in the Sessions, Worktrees and Conversations tabs.
When you close an agent, its session waits here. On a running worker of a bot,
the row's ··· menu also has Close session, which stops the worker and puts its
session in the ledger as closed by you.

![The ledger icon is the third one in the row of icons at the top of the sidebar](../images/ledger-button.png)

## Resume

Resume opens a closed session again in a tile, as the same session and with
its conversation. The ledger labels this action **Reopen**. The session opens on
the desktop it was last on. When that desktop is gone, the FAQ "Where does an
agent open when I resume it?" in [Desktop flow](desktops.md) says where it
opens.

Attn also resumes a closed session on its own when the session tends a seed and
the seed's wait ends: its deadline passes, or a message, an answer or news about
the seed comes first. [Waits](delegation.md#waits) says which and when.

Attn keeps a copy of some conversations that Claude Code would delete. The FAQ
"Which conversations does Attn keep a copy of?" says which. To keep a copy
forever, click **Keep conversation** on the session in the ledger. To delete a
copy and any saved messages for search, open the Conversations tab and click
**Forget…**, or run `attn conversation forget <id>`.

## Finding what was said

**Conversation search** (`conversation_search_enabled`) is experimental and off
by default. While it is on, Attn saves messages from you and your agents across
chats and terminals, including on outposts, so you and your agents can search
past conversations: you in the palette (Cmd+K, or Ctrl+Shift+K on Linux) and in
the **Sessions** tab, and both of you from a terminal.

Turn it on in **Settings → Experimental**, or from a terminal:

```sh
attn settings set conversation_search_enabled true
```

A message matches when it has every word you type, in any order. Endings do not
matter: `recipes` finds `recipe`. Common words such as `the` are left out, and in
a search that starts with a question word such as `why`, so are verbs such as
`choose` and `decide`. If no message has every word, Attn shows those with the
most of them and says so. Words in double quotes must follow each other, as in
`"on the phone"`.

### In the app

You can search saved messages in the palette or in the ledger's **Sessions**
tab. Both search conversations in the profile on screen, closed ones included,
once you type at least 2 characters of search words. Reading a found
conversation never starts or resumes the agent.

Each row shows the conversation's title and age. Below them it shows who spoke
(you, the agent or Attn) and the part of the best match that holds the most of
your words, with those words marked. Code, lists, headings and tables look as
they do in the message.

**In the palette.** Press Cmd+K (Ctrl+Shift+K on Linux) and type. The palette
filters agents and tiles as you type. Below the agents and tiles, **Said in
conversations** shows the best 3 matching conversations and a last row that
opens **Sessions** with the same search.

- Results that arrive never take your highlight. Until you press **↑** or **↓**
  or move the pointer over a row, it stays on the first agent or tile that
  matches, or on the last row when none matches. If you highlighted a
  conversation that a newer answer drops, it moves to the last row.
- Press **Enter** on a conversation to open it in **Sessions** at its best
  match. Press **Enter** on the last row to open **Sessions** with the search,
  even before results arrive.
- Dates (`today`, `yesterday`, `7d`, `30d`, `from:`, `to:`) and `dir:` narrow
  the conversation search as in **Sessions**. They still count as words for
  agent and tile names.
- Commands (`>`) and other palette prompts, such as snooze or move to desktop,
  never search messages.

**In the Sessions tab.** Open the ledger (Cmd+Shift+L, or Ctrl+Alt+L on Linux)
and type in the **Sessions** tab's filter field. The list then has two groups:

- **Sessions** holds the sessions whose name, id, agent, branch, folder, or
  profile has your words: the first three, with a link for the rest. It looks
  only at the rows already loaded.
- **Said in conversations** holds one row per conversation with a matching
  message, best match first. **Show more** loads the next 60.

**Live**, **Closed**, or **All**, `repo:`, `dir:`, and dates narrow both groups.
If `profile:` names another profile, **Sessions** lists that profile's sessions,
and **Said in conversations** says that message search covers only this profile.

Choose a row under **Said in conversations** to read its saved messages beside
the list, with the matches marked. The line under the title says whether the
session is live or closed, and names its agent, folder and branch, and its
machine when that is another one:

- **↑** and **↓** move through the list.
- **Enter** goes to the next match, and after the last one to the next
  conversation. **Shift+Enter** goes to the previous match.
- **Cmd+Enter** (**Ctrl+Enter** on Linux) goes to a live agent or resumes a
  closed session.
- **Forget…** in the row's **···** menu (or `.` in the list) deletes the saved
  messages. Attn's copy of the conversation goes too, unless an open seed keeps
  it.

### From a terminal

Search with `attn session search <words>`:

- Put a phrase in double quotes inside single quotes, so that your shell passes
  the double quotes on: `attn session search '"on the phone"'`.
- Messages from you and the last message of an agent run rank above an agent's
  progress lines.
- Filter with `--live`, `--closed`, `--repository <path>`, `--profile <name|id>`,
  and `--limit <n>` (10 conversations by default), or pass `--json`. Search
  covers one profile at a time: an agent's own profile inside a session, or the
  profile you used last outside one unless you give another with `--profile`.
- Each result lists one conversation: its session, how many messages match, and
  the best message with its cursor. Run
  `attn session transcript <id> --before <cursor>` to read that message and what
  came before it, or `--after <cursor>` for what followed, while the transcript
  still exists. Attn deletes the transcript of most chats when they close.

The FAQ "What does conversation search save, and how do I delete it?" covers
what Attn stores, where it stays, how long it is kept, and how to delete it.

## Reload

Reload restarts an agent in place with its saved conversation. "Reload this
agent" in the command palette (Cmd+Shift+K, or Ctrl+Alt+K on Linux), and Reload
session in the ••• menu on the agent's sidebar row, both run it. Reload
interrupts running work, and non-persistent state may be lost. In a chat,
that includes background commands and pending approval requests. The
exception is a chat whose folder is gone and that Attn can't restore:
Attn keeps its running agent, so the chat can still answer.

Agents can do the same with `attn agent reload <session-or-member>...`. An
agent may reload itself and the agents it delegated to, including delegates
of delegates, and the Chief may reload any agent in its profile, or
every agent there, chats included, with `--all`. A crew member's name resolves
to the member's current session, and asking for a member between sessions starts
nothing. Attn never reloads shells. Run `attn agent reload --help` for the
details.

## Forks

When a harness forks the conversation a tile shows, the tile moves to the fork,
which is a session of its own, and the conversation you forked from keeps its
session. These commands do this:

- `/fork` in [shared Codex](using-shared-codex.md#switching-conversations).
  The original stays open and hidden.
- `/branch` in Claude Code. The original closes into the Sessions ledger.

`/clear`, `/new`, `/resume`, Codex's `/side` and Claude Code's background
`/fork` leave no notice.

A notice over the top of the fork's terminal reads "Forked from" and the
original's name. When the original is closed, as after `/branch`, it reads
"Forked from an earlier conversation." **Open original beside this** opens the
original in the column right after the fork and moves the keyboard to it. A
hidden original comes back on screen, and a closed one resumes. The × dismisses the notice in every window.
On the fork's tile, the command palette offers the same two actions as **Open
original beside this** and **Dismiss fork offer**.

The notice shows only while no tile shows the original. If you open the
original some other way and later close its tile, the notice comes back. Open,
dismiss, closing the fork and a daemon restart end the offer for good. Either
way, the original stays in the Sessions ledger.

## Send files to an agent from outside Attn

A program on the computer that runs Attn can send files and a message to a
running agent of one profile, local or on an outpost. The agent receives them
as a message from you, so only a program you paired can send.

Pair a program once:

```sh
attn send pair --name "Capture"
```

Attn asks you to allow "Capture" and shows a 4-digit code. Check that the
command prints the same code, then click **Allow**. The program belongs to the
profile the app shows when you allow it, and sends only to that profile's
sessions. The command prints a token once. Keep the token where other programs
cannot read it, such as the macOS Keychain.

Send with the token on stdin:

```sh
attn send <id> --token-stdin --file data.csv -m "Totals look off in March" < token
```

`attn send sessions --token-stdin --json` lists the sessions the program can
send to: each live agent session of its profile, never a shell, with its id,
label, agent, state, the outpost's id (`host`) and name (`host_label`) when it
runs on an outpost, and when you last focused it in Attn. Repeat `--file` to
send more files. Attn types the message into the agent's conversation as yours. For each file, the message has an
`attn agent attachment <attachment-id> --out <path>` command that saves the file where the
agent runs, including on an outpost.

To see a profile's paired programs, open **Clients** in Settings or run
`attn send senders`. To stop a program sending, click **Revoke** there or run `attn send unpair <name>`. Run `attn send --help` for
the details.

## Call a model from outside Attn

A program you paired, as in [Send files to an agent from outside
Attn](#send-files-to-an-agent-from-outside-attn), can call a model through
Attn with its own instructions and input. Attn runs them unchanged, with no
tool that reaches outside the call and no memory of other calls, on your
harness's sign-in. Give the token on the first line of stdin and one JSON
request after it:

```sh
{ echo "$TOKEN"
  echo '{"purpose":"changelog-summary","system":"Summarize the text in one line.","input":"...","limit_ms":20000}'
} | attn model call --token-stdin
```

The command prints one JSON line with `text`, `harness`, `model` and
`model_ms`, the model's own time, and exits 0. A request can set a `harness`
(`claude` or `codex`) and a `tier` (`light`, `standard` or `deep`) or a
`model`. What it leaves out comes from two settings: `model_calls.agent`, the
harness (empty uses the harness for new sessions; plugin harnesses do not
answer model calls), and
`model_calls.model`, a
tier or a model id (empty uses `standard`). A tier picks that harness's model
for the tier, as the `model_tier_overrides` setting adjusts. An empty `input`
is refused, and Codex takes an `input` of at most 1,048,576 characters. When
the call fails or passes `limit_ms`, the line has `error` instead of `text`,
and the command exits 1. Stopping the command ends the call. Headless tasks
must be on.

While a paired program exists and you were at a computer that runs Attn, or
made a model call, in the last 4 hours, Attn keeps one Claude process started and waiting, so a call
waits only for the model. It holds 200 to 300 MB of memory and uses no CPU
while it waits. A call to Claude when no process is waiting starts its process
when the call arrives and waits for that start too. A call to Codex runs on
the Codex app-server your Codex sessions use, while one runs for your profile,
and starts Codex for the call otherwise. Every Codex call sends the
`AGENTS.md` in your Codex home folder to the model with the call's
instructions. Run
`attn model call --help` for the details.

`attn model log` lists the newest 100 model calls Attn made for the profile,
newest first, and `--since <duration>`, such as `6h`, lists every call of that
last stretch, up to 30 days. The log holds your paired programs' calls, and
Attn's own for session titles, the activity line, judging how a turn ends, the
attention supervisor, Codex session instructions and refining a Notebook
passage. An outpost's calls are in its home's log. Each row says when the call
arrived, its task (`paired-sender`, `session-title`, `session-activity`,
`classifier`, `attention-supervisor`, `session-instructions` or
`editor-refine`), the program and its purpose
for a paired program's call, the harness and model, how long it took and how
much of that was the model's, the tokens in and out, the cost, and whether it
was answered, failed, passed its limit or was stopped. The cost is what the
harness reported. Codex and TypeSafe report none, so Attn prices their tokens
at the price it knows for the model, or the one you set in
`session_cost.price.<model>`. The log marks such a cost with `~`, and shows
`-` when no price is known. Attn keeps
no instructions, input or answer, in the log or anywhere else. `--task <task>`
keeps one task's calls, `--sender <name>` one program's calls, `--profile`
chooses the profile outside a session, and `--json` prints the calls as JSON.
Deleting a profile deletes its calls.

`attn model costs` sums the model call log over the last 7 days, or over
`--days <n>` up to 30. It prints one row for each task, and one row for each
purpose of a paired program's calls, with calls, tokens, and cost, costliest
first. A `*` after a cost means some calls in that row have no price.
**Settings → Costs** shows the same table over the last day, 7 days, or 30
days. While the attention supervisor is on, both **Settings → Costs** and `attn
model costs` also show a separate section for the agent runs its notices
started: how many runs, how many agents, their tokens, and their cost. Because
an agent may have needed those runs anyway, they stay separate from the
supervisor's own model calls.

### Model pricing overrides

Configure custom token rates in **Settings → Agents and models → Model pricing overrides**:

- **Model overrides** (`session_cost.price.<model>`): add an exact model ID missing from Attn's built-in price table, or correct stale rates. Enter all five rates in USD per million tokens: **Input**, **Output**, **Cache read**, **Cache write · 5m**, and **Cache write · 1h** (use `0` for any unused rate). The override saves once the model ID and all five rates are filled in.
- **Codex auto-review billed as** (`session_cost.billed_as.codex-auto-review`): Codex reports its auto-review reviewer as `codex-auto-review` and picks the real model on its servers. Attn prices auto-review usage at the rates of the model you choose here (`gpt-6-luna` by default).

## Session activity and background compaction

Configure both in **Settings → Background agents**.

**Session activity** writes a short line on Home summarizing what each live
session is doing from excerpts of its transcript. It is off by default. Pick a
**Model** (`activity.config`) first, then turn on **Generate activity lines**
(`activity.enabled`). That sends transcript excerpts to the chosen model on your
account. Attn skips any session whose transcript has not changed since its last
line, so it makes no model calls for blocked and finished agents while Home
stays open.

Activity updates run only while you are using Attn (`activity.intervals`, from
30 to 3,600 seconds each):

- **Refresh on Home:** every 120 seconds by default while you view Home.
- **Refresh elsewhere:** every 300 seconds by default while you use another part
  of the app.
- **While away:** updates pause.

**Compaction** replaces a long conversation with a summary:

- **Headless runs** (`headless_context_window_cap`): sets the token budget for
  background runs, from 10,000 to 2,000,000 tokens. Leave it empty to use the
  default of 128,000 tokens.

## Task runner

**Settings → Task runner** shows the durable background jobs for this profile,
most recent first, such as generating session titles, writing activity lines,
and converting documents. Periodic maintenance jobs are not listed here.

Each row shows the task's state and attempt count, plus the next scheduled
attempt, last error, and expandable **Diagnostic output** when present. When a
task exhausts its retries, Attn raises a notification. Select **Retry** on any
`failed` or `dead` task in **Settings → Task runner** to run it again.

## Details

<details>
<summary>Why did my worktree disappear?</summary>

Attn's hourly cleanup removes a worktree on any machine after 7 idle days by default, whether or not its branch is merged. Change that window with **Idle days before cleanup** in **Settings → Files and locations**. When a volume has less than 12 GB free, cleanup also removes worktrees idle for at least 3 days, longest idle first, until free space returns to at least 12 GB. Before a machine first removes an unmerged worktree, Attn waits 3 days and shows one warning under the bell. The warning lists the worktrees about to be deleted on that machine and leaves out those with unfinished changes by default. Click a worktree to open it in the Worktrees tab. Cleanup covers every worktree of a repository where Attn has made one, except a worktree you added with Git that no Attn session or seed has ever worked in.

Committed work stays in the repository on its branch. Cleanup never deletes the
branch. Before removing a worktree, Attn writes a small record to the
repository's local Git on the same disk: the worktree's path, branch, and
commit. Nothing is pushed or copied elsewhere, and Attn does not store a second
copy of committed files. When you restore the worktree, or resume a session or
seed that ran there, Attn recreates the worktree at the same path from that
record. By default, a worktree with uncommitted or untracked files stays on
disk. Only when **Remove worktrees with unfinished changes** is on does Attn
store those files in the record too, so restoring the worktree puts them back.
Attn also leaves a note on the seeds that worked in the worktree.

Cleanup drops ignored build output that a build or install recreates: a folder carrying a `CACHEDIR.TAG`, such as a Rust `target`, a `node_modules` or Python virtual environment whose package manager left its state inside and whose manifest sits beside it, a pnpm workspace member's `node_modules` when the workspace root holds that state, and a `__pycache__` holding only compiled Python. A symlink under such a name, or a `bazel-` link beside a Bazel workspace file, goes as a link, and its target stays untouched. A repository can declare more of its own build output in `.attn/rebuildable`, described below. A worktree with any other ignored file, such as a local `.env` or a folder that mixes build output with notes, stays. A worktree that holds another worktree of the repository stays too, even inside a build folder, unless the repository declares that path rebuildable and the inner worktree's commits are on a branch. Then both go. Cleanup also leaves a worktree that any process works in, such as a shell or an editor, apart from Git's own file watcher, which cleanup stops.

The Worktrees tab's Removed list shows when each worktree went and why. When a repository's folder is gone, Attn stops tracking the repository and drops its worktrees from the active list. The Removed list shows them and the repository as forgotten. Creating a worktree in that repository with Attn tracks the repository again, along with its existing worktrees, and any worktree you kept stays kept. For a session that ran in a removed worktree, see the FAQ "Why can't I resume a closed session?".
</details>

<details>
<summary>Does closing an agent's tile stop the agent?</summary>

Yes, when it is the agent's only tile. Cmd+W (Ctrl+Shift+W on Linux) on it, or Close session in the ••• menu on its sidebar row, stops the agent and puts its session in the ledger as closed by you, ready to resume. When another tile still shows the same agent, Cmd+W closes only the tile you're in. On a tile that isn't a terminal, such as markdown or a browser, Cmd+W closes only that tile. Attn refuses to close the Chief's session, and [the Chief](chief.md) says how to close it. Attn also refuses to close a crew member's session until the member files its letter. An agent that exits cleanly also closes its session, ready to resume, and the ledger says it closed by itself. When the agent crashes or something kills it, the agent's tile stays and shows "Agent stopped", with Resume to continue the conversation and Close to close the session.
</details>

<details>
<summary>Does an agent ask me to trust its folder?</summary>

Not in a folder Attn knows you trust. Claude Code and Codex ask whether to trust a folder the first time they work there. Attn settles that question before the agent starts when the folder is in one of these places:

- The projects folder of the machine that runs the agent (`projects_directory`, `~/projects` by default), or any folder under it.
- The profile's Notebook, where crew homes are, or any folder under it.
- A folder where an agent session in the profile has started a conversation, on any machine.
- A repository where an agent session in the profile has started a conversation: any folder in it, any of its worktrees, and any other clone with the same `origin`.

The rule holds for every way Attn starts an agent: a session you open, a delegation, an automation run, and a crew member. For Claude Code, Attn saves the trust in `.claude.json` on the main repository, or on the folder itself outside a repository, and notes it in the daemon log. Remove that entry to take the trust back. For Codex, Attn answers the question for the session and writes nothing to `config.toml`, as [shared Codex](using-shared-codex.md#folder-trust) describes. A folder you marked untrusted in Codex stays untrusted.

In any other folder the harness asks, and the session waits for you at the question. `attn state explain` says so. An automation run never waits at the question. It fails and says why, as [Automations](automations.md) describes.

OpenCode, agy and Pi chats start without a folder-trust question. Pi skips a folder's own `.pi` settings and extensions until you trust the folder in Pi. A Pi chat connects to attn as an MCP server named `attn`, so do not name another server `attn` in Pi's `mcp.json`.
</details>

<details>
<summary>Why can't I resume a closed session?</summary>

Resume starts the session's own harness in the session's saved directory, with the model and effort the session launched with. Attn warns you when that directory is now on a different branch.

The ledger refuses to resume, and says why, when:

- The harness isn't installed or can't resume.
- Attn saved no launch settings or conversation id for the session.
- The harness no longer has the conversation and Attn has no copy. The reason says when Attn deleted a copy.
- The session's profile was deleted.

When Attn removed the worktree, Reopen puts back the checkout it saved and starts in the same subfolder. If the branch moved since, or the saved checkout is missing, Reopen offers nothing and the reason says how to go on, such as `attn worktree discard` to drop the save. When the directory went some other way but its branch is still local, Reopen puts the worktree back at the branch's current tip and starts in the same subfolder. Resuming the session's seed, mail that wakes its waiting tender, and reviving, reloading or showing a session on this machine do the same. A handover or delegation into a new worktree for the saved branch at the saved path puts the saved checkout back; one for another branch or path is refused while the work stays saved. [Waits](delegation.md#waits) says what happens when that mail can't resume the tender. If the branch no longer has that subfolder, the ledger offers "Recreate the worktree", which starts at the worktree's root. If only a remote has the branch, it offers "Fetch, recreate, reopen". The ledger offers nothing for a missing directory when Attn cannot tell where the worktree was, something else now occupies that path, git still has a worktree on another branch or a detached HEAD registered there, the branch is gone, or the branch is checked out somewhere else. `attn session show <id>` prints the same verdict. `attn session reopen <id> --action recreate_worktree_and_reopen` (or `fetch_recreate_and_reopen`) runs those actions from the terminal.

While Attn is removing a checkout or putting it back, it doesn't reopen or resume a session there, and seed mail doesn't wake one. If putting it back stopped partway and the folder is still there, the reason says how to go on: make the checkout clean, delete the worktree and reopen. The sweep leaves such a checkout for you. To get the saved checkout back instead, move that folder away and off its branch, then run `attn worktree restore <path>`; to keep the folder as it is, run `attn worktree discard <path>`.
</details>

<details>
<summary>Why is Attn keeping my worktree?</summary>

The worktree's row in the Worktrees tab, and `attn worktree list`, say what keeps the worktree, and selecting the row shows the full reason. Cleanup keeps a worktree for any of these reasons:

- **You kept it, or something is using it:** you chose **Keep** on the worktree, a live session or another process (such as a shell or an editor) is working inside it, an Attn checkout operation is running on it, a Git operation (such as a rebase or merge) is under way, or a Git lock file is present. When no process is running inside the worktree, the reason says which lock file is stale so you can delete it to let the worktree go.
- **It has not been idle long enough:** the worktree was used within the idle window (7 days by default), or within 3 days while free disk space on its volume is under 12 GB.
- **It has unfinished changes or state Attn cannot save** (checked once the worktree is old enough to go): uncommitted or untracked files when **Remove worktrees with unfinished changes** is off (or when Attn cannot confirm that saving them leaves at least 10 GB free on the volume), worktree-local Git state that saving would lose, a plugin setup that the plugin cannot save, ignored files that no build or plugin recreates, or another worktree nested inside it.
- **Git or Attn cannot track or restore it:** the worktree is on no branch (a detached `HEAD`), Git reports it locked, its directory is gone, restoring an earlier save stopped partway, or you added it with Git yourself and no Attn session or seed has ever worked in it.
- **Cleanup is paused or waiting:** automatic cleanup is turned off on that machine, the machine is in its 3-day warning wait for unmerged worktrees, or the machine is an outpost that cannot reach its home. During that wait, the Worktrees tab and `attn worktree list` mark those worktrees "about to be deleted".

To let worktrees go whose build leaves other ignored files, such as a binary at the root, commit a `.attn/rebuildable` file to the branch the repository merges into. It holds one path pattern per line, from the repository's root: `*` matches within one folder name, a pattern covers everything below it, and `#` starts a comment. Attn reads the file from that branch, so it also covers worktrees made before it. Removing a worktree deletes what the file declares without saving it, so list only what a build or tool makes again.

The Worktrees tab shows whether a branch is merged once Attn checks it, and lets you filter by `merged` or `deleting`. Merged worktrees go without the 3-day warning wait and stay off the warning list. If a branch merges during those 3 days, its worktree can go before the wait ends. Attn first checks a branch once its worktree has been idle for the idle window (7 days by default), or when low disk space makes the worktree eligible for removal before that wait ends. Until then, the worktree shows no merged state. After that first check, Attn checks the branch once a day, even if someone uses the worktree again. If you choose **Keep** on a worktree, Attn does not check its branch. Any merged state the worktree shows is from before you kept it and can be out of date. A branch counts as merged when GitHub shows its pull request merged, or when its work is already in the branch the repository merges into (shown next to the repository), including squash merges and rebases, even when that branch moved on in between. Attn compares the changes, so a branch whose changes were edited while landing does not count. For a GitHub repository, Attn learns that branch from where its pull requests merge. For a repository on any other host, Attn uses `origin/HEAD`. If Attn cannot read whether a branch is merged, that branch counts as not merged during the 3-day warning wait, and an unknown merged state never keeps a worktree by itself after that.

Idle time starts at the newest session activity, Git activity (commit, index, or `HEAD` change), or worktree creation. Because Attn inspects a worktree's files only once the worktree is old enough to go, a recent worktree shows its last use and a "removing in" countdown instead of its unfinished changes or ignored files. The countdown means only that Attn checks the worktree when the countdown ends, so any contents check can still keep the worktree. Once cleanup keeps a worktree for its contents, it checks those files again after a day or once someone uses the worktree. If cleanup kept a worktree for unfinished changes and **Remove worktrees with unfinished changes** is on, cleanup checks the worktree every hour instead. Before removing any worktree, cleanup checks it once more and keeps it if anything changed, someone used it, or its volume has enough free space again.
</details>

<details>
<summary>What happens to my agents when the daemon restarts or my machine reboots?</summary>

Your agents run outside the daemon, so a daemon restart leaves them running. If the daemon can't run its terminal host, new terminals fail to start, and the error says how to get the host back. After a reboot, Attn starts each agent's harness again on its desktop with the conversation resumed, without you opening anything. Agents on an outpost come back when the home reconnects to the outpost. Anything the agent was running stopped with the machine and nothing tells the agent to continue, so each agent waits at its prompt and is owed a turn. A shell stays marked recoverable until you open it, and then starts as a new shell.
</details>

<details>
<summary>Which conversations does Attn keep a copy of?</summary>

Only Claude Code's, since Claude Code prunes its conversations after 30 days and the other harnesses keep their own. Attn copies a conversation in any of these cases:

- The conversation belongs to the latest delegation of an open seed.
- A crew member's letter points at the conversation's session. A letter filed before Attn kept crew transcripts stores no session.
- You keep the conversation with Keep conversation on its row in the Sessions tab, Keep forever in the Conversations tab, or `attn conversation keep <session-id>`.

Attn waits until a live conversation has been idle for a day before it copies the conversation. It stores the copies compressed in `~/.attn/conversations/`. When you resume a conversation that Claude Code no longer has, Attn restores the copy first. When no seed, crew letter or keep needs a copy any longer, Attn deletes the copy 14 days later. The Conversations tab shows the date. Forget deletes any saved search messages of that conversation across your profile first, then deletes Attn's copy right away, leaving Claude Code's files alone. While an open seed needs the copy, Attn still deletes the saved search messages and keeps the copy, and lists those seeds. When crew letters point at the copy, the app lists them before you confirm. **Forget now** then removes their session records and deletes the copy, and the letters stay. From a terminal, `attn conversation forget <id>` refuses to delete the copy until you pass `--unlink-crew-letters`, which removes the letters' session records and deletes the copy while leaving the letters in place.

If a crew member's home or letters cannot be read, Attn keeps copying and listing other conversations, pauses expiry, and refuses to delete a copy until Attn can read the home and letters again. A warning lists the unavailable paths. Expiry resumes once they are readable again.
</details>

<details>
<summary>What does conversation search save, and how do I delete it?</summary>

- **What Attn saves.** While `conversation_search_enabled` is on, Attn saves every message from you and your agents in chats and terminals, including on outposts. It saves no tool calls, no tool output, and no conversation summaries that a harness writes, and it redacts the secrets that it recognizes, such as API keys. A password in a plain sentence is saved. Attn never records the words of a search.
- **Where it stays.** Messages are stored in `said/said.db` inside your home's data folder (`~/.attn/said/said.db`). That folder moves when you move your home. Attn's database backups do not include `said/said.db`.
- **How long it stays.** Messages stay while a session is live and for `conversation_search_days` days after the session closes (30 by default, from 1 to 365). An hourly job deletes expired messages. Messages of a deleted profile are also deleted within the hour.
- **How to delete it.** Choose **Forget…** in the **···** menu of a found conversation in the **Sessions** tab, click **Forget…** in the **Conversations** tab when Attn keeps a copy, or run `attn conversation forget <session-or-conversation-id>`. In the app, Forget asks first. Attn deletes the conversation's saved messages across every session of your profile first, then deletes Attn's kept copy if one exists. When an open seed keeps Attn's copy, the saved messages still go, the copy stays, and Attn says both. When crew letters point at the copy, **Forget…** in the app unlinks them and leaves the letters in place (from a terminal, pass `--unlink-crew-letters`). Anything said later is saved and can be found again. The harness's own files stay untouched. New messages pass through Attn's event log, so a database backup made soon after a message can hold it until Attn deletes that backup.
- **Turning the setting off.** Setting `conversation_search_enabled` to `false` stops saving new messages and hides message search in the palette and the **Sessions** tab (`attn session search` refuses with `search_off`). Messages already saved stay until their days run out, or until you forget them.
- **Why an older chat is not found.** When you turn `conversation_search_enabled` on, Attn saves what was said so far in every session that is open then. Sessions closed before that are not saved. Saved messages are also gone once `conversation_search_days` days pass after a session closes, or after you forget the conversation.
</details>

<details>
<summary>How do I keep a worktree forever, or let it go again?</summary>

To keep a worktree forever so automatic cleanup never removes it, choose **Keep** on its row in the Worktrees tab or run `attn worktree keep <path>`. Choose **Unpin**, or run `attn worktree unkeep <path>`, to let the next hourly cleanup judge the worktree again. From a cleanup warning under the bell, on this machine or another, choose **Keep all** to keep every listed worktree. Choose **Undo** to take that back. To stop automatic removals on this machine without losing your kept worktrees, turn off **Remove idle worktrees automatically** in **Settings → Files and locations** (on an outpost, run `attn settings set worktree_sweep_enabled false`). Worktrees that would otherwise go then show "eligible now; the sweep is off".

To change the 7-day default window (1 to 365 days), set **Idle days before cleanup** in **Settings → Files and locations** or run `attn settings set worktree_cleanup_idle_days <days>`. To run a cleanup pass now instead of waiting for the hourly one, click **refresh** at the bottom of the Worktrees tab or run `attn worktree refresh`. `attn worktree list` shows each worktree's status and when cleanup checks it next. To see what cleanup would remove right now without changing anything, click **preview cleanup** at the bottom of the Worktrees tab or run `attn worktree preview`. The preview lists each worktree that would go, how much space it would free, and what keeps every other worktree. Because reading a large checkout can take minutes, the preview prints each worktree as the check runs.
</details>

<details>
<summary>How do I find an old session in the ledger?</summary>

The Sessions tab shows Live, Closed or All. A shell leaves the ledger when you close it or it exits, since it has no conversation to resume. The filter narrows the tab with `repo:name`, `profile:name`, `today`, `yesterday`, `7d`, `30d`, `from:2026-09-01 to:2026-09-05`, `dir:path`, or plain words. Words and `dir:` filter session names only among the rows already loaded, so load older rows from the "older" link in the status bar first. While conversation search is on, the same field also searches what was said: see [Finding what was said](#finding-what-was-said). Your Live, Closed or All choice, repository, profile and dates stay set the next time you open the ledger. `attn session list --closed --last 7d` reads the same ledger from the terminal.

Keys in the ledger:

- `/` jumps to the filter.
- `[` and `]` switch tabs.
- `Enter` runs a row's main action. On a row under **Said in conversations** it goes to the next match.
- `.` shows the row's other actions.
- `1` to `9` run the nth action.
- `y` copies the row's path.
- `?` lists every key.
</details>

<details>
<summary>What happens when I delete a worktree myself, and how do I get it back?</summary>

Delete on its row in the Worktrees tab, Cmd+Backspace (Ctrl+Backspace on Linux) on it in the launcher's worktree choices, or `attn worktree delete <path>`, saves the checkout in its repository's local Git under `refs/attn/worktrees/` and removes it. While a session works in it, Attn keeps it and lists your profile's sessions: choose Close sessions and delete on its row, or run `attn worktree delete --close-sessions <path>`, to close them first. Without that choice, a program working in it, such as a dev server, keeps it too until you stop it. A session of another profile keeps it either way: Attn neither shows nor closes that session, so close it from its own profile. The local branch, its commits and its stashes stay. A worktree that a plugin set up stays unless that plugin can save its setup and set it up again. For a worktree Attn did not make, every installed worktree plugin counts. The plugin SDK's README says how a plugin does this. Attn also refuses a worktree whose ignored files or Git state it cannot save. The Removed list records the deletion as made at your request.

A worktree with uncommitted or untracked changes is refused. The refusal lists the changed and new files and how much they hold, because saving them writes them into the repository's local Git, where anyone who can read the repository can read them. Nothing is pushed. Commit or stash them, or save exactly those changes with the worktree: choose Save changes and delete on the row in the Worktrees tab, or run the command the refusal prints, `attn worktree delete --save-changes <token> <path>`. If a file changes after the refusal, the token no longer matches and Attn refuses again with the new list.

The Worktrees tab and `attn worktree list` show each saved worktree under its repository with when Attn saved it. Restore on its row, or `attn worktree restore <path>`, puts it back at the same path, without a session. Reopening a session that ran there, or resuming its seed, puts it back too. Saved changes come back as they were, staged changes staged. When you delete a worktree made again at the same path on the same branch, restoring puts back this newer checkout, and the older save stays under `refs/attn/worktrees/`. Each save at a path is its own row; when a path holds several, the commands the list prints add `--generation <id>` to pick one. Restore refuses, and the work stays saved, when the branch is checked out in another worktree (the refusal says which, so you can open that checkout instead or free the branch there), when the branch moved since Attn saved the worktree, or when something else is at the path. The saved row shows the problem and the last failure.

Discard… on a saved row, or `attn worktree discard <path>`, drops a save you no longer want, keeping the branch and whatever is at the path. It first lists what only the save holds, the commits no branch, remote or tag reaches and the saved files that differ from the commit it was saved at, and changes nothing. Choose Discard for good, or run the command it prints, `attn worktree discard --confirm <token> <path>`, to discard it. If what it would lose changes in between, the token no longer matches and Attn lists the loss again.

When Attn saves a worktree, it records as owner the profile whose sessions worked in it, or for a worktree no session worked in, the profile that deleted it. Only the owner sees the saved state's details and changed files, restores it or discards it. Other profiles see that it is saved. A save has no owner when Attn removed an unworked worktree itself, when you deleted one from a shell with no profile, or when several profiles worked in it and none of them deleted it. A save with no owner, like a live worktree's unfinished changes and saving them, belongs to the profiles whose sessions worked in the worktree, or to every profile when none did. From a shell outside an Attn session with more than one profile, pass `--profile <name>`.

**Remove worktrees with unfinished changes** (`worktree_sweep_dirty_enabled`, off by default) in **Settings → Files and locations** lets automatic cleanup save unfinished changes to local Git the same way. It applies to this machine only, controls the preview too, and runs only while saving leaves at least 10 GB free on the volume. With this setting off, cleanup keeps every worktree that has unfinished changes. Turning off **Remove worktrees with unfinished changes** or **Remove idle worktrees automatically** never stops a saved worktree from coming back.
</details>
