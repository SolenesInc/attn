# attn feature map

This map is the maintained source for what each attn feature is, how people
and agents reach the feature, and how to drive the feature on a non-production
instance. Read the map before checking a change live. Find the feature's file in
the index, then drive every way in. A proof through one convenient way in is
incomplete while the file lists other ways in.

A feature is in one of two forms. A **card** is a short `<id>.md` with its
checks beside it in `<id>.drive`, which `drive <id>` runs on an instance. A
feature without a `.drive` file is still in the **older form**, where a recipe
in its "Driving it" section holds the steps in prose. Write a new feature as a
card. In the older form, change what your change made wrong, and leave the
rewrite to work of its own.

Where a file names Go of the daemon as a source, such as
`rust/attnd/sessions/src/launch.rs`, the running code is its counterpart in `rust/`,
mostly a file of the same name: `git ls-files 'rust/**/launch.rs'`.

## Audiences

- **People**: the user, through the app and their own shell.
- **Agents**: the agents attn runs. They read the prompts attn sends them
  and call attn's commands from scripts over `/mcp`, or run the `attn` CLI, so a tool `<family>_<verb>` in a feature
  file is a function of such a script ([agent-tools.md](agent-tools.md)).
- **Maintainers**: the agents and people changing attn itself. This map is
  written for them.

In the index, "both" means people and agents.

## Baseline preconditions

- A fresh named instance, launched as [../SKILL.md](../SKILL.md) describes:
  built from this checkout, the mock agent for `claude` and `codex`, headless
  model tasks off, the mock GitHub and a scratch tool home (`ATTN_TOOL_HOME`).
  The doctor passes before the first action.
- On a fresh app, What's new covers the home screen and holds the palette
  and most shortcuts. Close it first: `bridge wait
  '{"target":{"key":"whats-new-dialog"}}'`, then
  `bridge key '{"chord":"escape"}'`.
- If a feature needs realistic data, its file says so: a card under Traps, the
  older form in the preconditions.
  Copy production data out read-only, and never point an instance at `~/.attn`.
- If a feature needs more in the daemon's environment, its file says so in the
  same place. Append the feature's `export` line to the env file, stop the
  daemon, and start the daemon again as [../SKILL.md](../SKILL.md) describes.
  Of the env file, the daemon keeps only the login basics, such as `PATH`,
  and the `ATTN_*` variables
  ([Instances](../../../../docs/internal/instances.md)). A variable an agent
  needs, such as `CLAUDE_CONFIG_DIR`, goes in a wrapper that
  `ATTN_CLAUDE_EXECUTABLE` or `ATTN_CODEX_EXECUTABLE` names, as
  [agent-tools.md](agent-tools.md) does.
- Never drive an instance this run did not start.

## Driving conventions

### The instance shell

- "The instance shell" is a command that starts with
  `. /tmp/drive-attn-<name>.env &&`. The prefix sources the env file that the
  Launch section of [../SKILL.md](../SKILL.md) writes. Every command in these
  files runs there, written without the prefix, unless a step says otherwise.
- Each command starts in a fresh shell, so a variable, shell function or
  background PID that one command sets is gone by the next command. To keep a
  variable, append it to the env file through `$DRIVE_ENV`, which holds the
  path of the env file, in the command that sets it:
  `P=$(mktemp -d /tmp/drive-attn-<feature>.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
  Later commands see what you appended, and a later append of the same name
  wins.
- To keep a background PID, wrap the start in braces:
  `{ python3 -m http.server 8765 & echo "export SRV=$!" >> $DRIVE_ENV; }`.
  Without the braces, the `&` after the prefix backgrounds the prefix too, and
  `$DRIVE_ENV` is empty in the foreground.
- `wait` and `$?` reach only a process that the same command started. To get
  the exit code of a background process, make the subshell that started the
  process write the code to a file, as [doc-store.md](doc-store.md) does.

### Entrypoints and harnesses

- People: `bridge` input (`key`, `type`, `press`, `hover`, `drag`, `scroll`)
  for shortcuts, the palette and controls, and `./attn` for the
  person's own shell.
- Agents: a mock agent whose fixture runs the verb with an `attn` action.
  `./attn` from the instance shell stands in for an agent only on a verb
  that needs no session. A verb whose answer depends on the caller (close,
  reload, snooze, `attn terminal`, `attn turn`) behaves differently from a
  plain shell, so drive the agent's side through the mock.
- The person's own shell can act as a session with `--session <id>` or
  `--source-session <id>`. Acting as a session this way is an entrypoint of its
  own and a way to set up, never proof of what an agent can do.
- Triggers: cause the real event (an agent stops, a note rings, a pull
  request changes on the mock GitHub) and observe what follows. Where the
  mock cannot raise a harness's event, you may call the hidden hook verb that
  the harness would call (`./attn _hook-<event>`). Say so in the step.
- Protocol reads, sessions and terminal input: `wsctl`.
- System-wide keys, which `bridge` cannot send because `bridge` reaches only
  the app's own windows: the repository's input driver, as
  [quick-capture.md](quick-capture.md) sets it up.
- Plain shell tools set up state and read it: files, `git`, `jq`, `curl` against the
  mock GitHub, `file`, `stat`, `pbpaste`, `python3 -m http.server` for a
  local page, and the repository's own scripts a file names. A recipe that
  starts a process in the background keeps the PID from `$!` in the env file
  and stops the process by that PID. A recipe never stops a process it did not
  start, and never by name or by a PID it looked up.
- A verb that calls a harness CLI itself, outside the daemon, never reaches
  the mock agent. The recipe for such a verb puts a stand-in on `PATH`, as
  [vision-check.md](vision-check.md) does.
- `./attn` is this checkout's build, run in the instance shell. `wsctl` and
  `bridge` are the shell functions the env file defines. Every command is
  literal: keep names, flags and JSON as written.

### Sessions and the mock agent

- `wsctl add-session --cwd <dir> --agent <harness> --label <label> --id
  <session>` starts a session on the profile's current desktop beside the
  active tile, with or without `--place`.
- `wsctl input`, `screen` and `attach` take a session id and reach the
  session's terminal, so `--id <session>` works wherever a feature file writes
  `--id <terminal>`. `<terminal>` is a session's terminal id: the
  `terminal_id` of the entry in `wsctl list`'s `terminal_bindings` whose
  `session_id` is the session. A reload, a resume or a crew start can start a
  new terminal, so read a terminal id again after one.
- A shell's id, which `bridge` actions take as `sessionId`, is the `id` of
  its entry with `"agent": "shell"` in `wsctl list`. Files call the id
  `<shell-id>`.
- The mock reads `.attn-mock-agent.json` from the session's folder at launch.
  A fixture is literal JSON: the mock expands no environment variables, so
  write each path in the fixture in full, such as the path that `<A>` stands
  for. The mock tries turns in order, and the first turn whose `includes`
  matches runs.
- A mock turn stays `working` for at least 1.5 seconds, so a reply on screen
  does not mean the turn ended. Before the next prompt, re-read
  `./attn agent peek <session>` until the `state:` line no longer shows
  `working`.
- The mock prints at the terminal's width, 80 columns by default, so a long
  line wraps anywhere. Match a line's first words. A refused `attn` action
  shows as a `mock agent error:` block.
- Text typed through `wsctl input` counts as the user typing: attn types no
  ring, answer or quick capture into that terminal for 30 seconds after the
  text. A mock `claude` is the exception: what reaches it through its mod
  ([Mock agent](../SKILL.md#drive)) does not wait.

### In the app

- Prefer stable handles to coordinates and tab order: element keys, an
  element's role and accessible name, action ids, palette command ids, session
  and seed ids. `bridge tree` prints every element with its key, role and name.
- A target names an element by key, `{"key":"sidebar"}`, or by role and name,
  `{"role":"group","name":"Agent t2"}`. [Native app](../../../../docs/internal/native-app.md#automation)
  says how a target matches.
- Shortcuts: press the platform's binding with `bridge key '{"chord":"..."}'`.
  `mod` is ⌘ on macOS and Ctrl on Linux. The binding for an action id is in
  `native/crates/attn-app/src/keymap.rs`, which holds one table for macOS and
  one for Linux.
- The palette: press `mod+shift+k` (`ui.commandPalette`; `mod+alt+k` on
  Linux), type the command's title with `bridge type` into `palette.field`,
  then press `Enter`. The map names the command id, and you type its title.
- Settings: press `mod+,` (`ui.openSettings`; `mod+shift+,` on Linux), then
  press the section's nav button, `settings.nav.<section>`.
  [settings.md](settings.md) lists the section ids.
- `bridge press`, `hover`, `drag` and `scroll` wait for their target to show
  and stop moving, scroll it into view, and reply with a receipt that says
  which element the input landed on. Read the receipt before you trust the
  step. `at` aims at another point of the box, as fractions of it.
- `bridge type` focuses its target first, then types. `bridge key` sends the
  key to whatever holds the keyboard.
- `bridge run '{"name":"<action id>"}'` dispatches an action without its key.
  It is a way to set up, as [../SKILL.md](../SKILL.md#drive) says.
- On a shared Mac, keep the parked launch and use only the bridge's input,
  as [../SKILL.md](../SKILL.md#launch) requires. The bridge's input takes no
  focus and leaves the pointer alone.
- On Linux, run every command that reaches the app inside one
  `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'`.

### Waiting

- Wait on real signals, never on sleeps. In the app, `bridge wait` waits for
  a target to show and stop moving, or with `gone`, to go. `bridge state` with
  `includes` waits until the slice holds a text, and with `expect` until the
  slice's fields hold their values. Each gives up after 30 s, or the payload's
  `timeout_ms`, and says what it waited for.
- A read right after a native key, a click or a command can run before the
  daemon answers. Where a step names a state, re-read the command or
  `bridge` read that shows the state until the state appears, with a deadline
  that fails the run: 30 seconds unless the step names another deadline. The
  words of a check have [deadlines of their own](#the-form-of-a-check).
- For an agent, re-read `./attn agent list` or `./attn agent peek <session>`
  until the state or reply you expect appears, with a deadline that fails
  the run.

### Runs

- In the older form, start each recipe from the baseline unless the recipe's preconditions say
  otherwise. When the next recipe needs a clean instance, remove what the
  earlier recipe created, but never remove the proof.
- In the older form, make a proof folder in each recipe's preconditions with `P=$(mktemp -d
  /tmp/drive-attn-<feature>.XXXX)` and append `P` to the env file as above.
  `bridge` JSON is single-quoted, so write the path out in the JSON. `<P>`
  stands for the path of that folder.
- Drive each way in once, in the file that documents the way in. Other files
  link to that file. When the harnesses cannot reach a way in, a card lists the
  way in under By hand with what it needs. The older form keeps the step, states
  in it that the harnesses cannot reach the way in, makes the step fail, and
  puts the reason in Gotchas.

## Proof and skip reporting

Follow [Evidence](../SKILL.md#evidence) for what to capture, and add these:

- App proof is a `bridge` read (`state`, `find` or `tree`) and a
  `bridge shot` that shows the instance marker
  ([instances.md](instances.md)).
- CLI proof is the command, stdout, stderr and exit code.
- Record the feature id and the way in with every artifact.
- Report a way in you could not reach with the command you tried and the
  precondition that failed. Never report a skipped way in as verified
  through another.
- When a precondition the baseline lacks blocks a check or a recipe, it fails.
  Put the reason under Traps, or under Gotchas in the older form. Never weaken a
  check or a recipe to make it pass.

## The form of a card

`palette.md` is an example. A card states what a reader cannot get from the
checks, `--help` or the key tables, and nothing they already say. Make one
point in a bullet, in full sentences that say how its facts relate. A card has
these parts, in this order:

1. `# <Name>` and one short paragraph from the user's point of view: what the
   feature is and what it is for.
2. A list of the ways in: **People**, **Agents**, and **Triggers** when
   something starts the feature without anyone invoking it. Write "None." when
   people or agents have no way in. Name an `attn` command without listing its
   flags, which `--help` does.
3. `## Differs`: how the feature behaves under each [context](#contexts) that
   changes it, and the rules that no check shows, such as an order or a limit.
   Leave out a context that changes nothing.
4. `## Traps`: what wastes or invalidates a run, and what looks broken and is
   not, or looks right and is not.
5. `## By hand`: each way in that no check can drive, with what it needs and
   what proves it. Leave the section out when there is none.

Write a shortcut as its action id in backticks, such as `ui.actionMenu`, never
as keys. The key for each platform is in
`native/crates/attn-app/src/keymap.rs`, and the page and the checks read it from
there. Name no source file and no list of tests, because `git grep` finds both.

Keep a card under the limit of `scripts/check-agent-docs`. When it is over, move
what a check can prove into the `.drive` file, and cut what `--help`, the screen
or a search shows.

## The form of a check

A `.drive` file is a bash script in parts. The lines before the first `drive`
line are the setup. Each `drive "<what holds>"` line starts a check, and the
words under it act and look:

```bash
app
W=$(folder)
B=$(agent pal-b "$W")

drive "Typing narrows the list, and Enter goes to the agent"
  key ui.actionMenu
  text "pal-b"
  named palette.count "1 of *"
  key enter
  hides palette
  onscreen "$B"
```

| Words | What they do |
| --- | --- |
| `app` | Waits for the app that you launched, and closes What's new. The setup of a feature that people reach in the app starts with it |
| `folder`, `agent <name> <folder> [harness]`, `shell <name> [folder]` | Make a folder or start a session, and print its path or id. An agent has settled when the word returns |
| `say <id> <text>`, `types <id> <text>`, `settle <id>` | Send a prompt once the agent has settled, type without Enter, or wait until the agent is not working |
| `sees <id> <text>` | The session's screen shows the text |
| `attn <args>`, `run <command>` | Run a command and keep its output and exit code. An exit code other than 0 does not fail the check |
| `prints <text>`, `lacks <text>`, `exits <code>` | Judge that output or exit code. Use them right after the command, because the other words replace the output |
| `id_in <regular expression>` | Prints the first match in the last output, such as the screen that `sees` read |
| `becomes <text> <command>` | Runs the command again until it prints the text |
| `restart_daemon [NAME=value]` | Stops the instance's daemon and starts the installed app's one, with those variables in its environment, and waits for the app to connect |
| `keep_order`, `to_end <desktop id>` | Puts the order of the desktops back after the check, or moves a desktop to the end of the order |
| `session <id> <jq path>` | Prints a field of a session in `wsctl list`. A field that is not set prints `null`, and so does a misspelled one |
| `desktop_of <id>` | Prints the id of the desktop that a session is on |
| `setting <name> <value>` | Sets a setting, and puts it back after the check, or at the end of the run when the setup set it |
| `closes <id>` | Adds a session that attn started, such as a delegate, to those that the end of the run closes |
| `there <path>`, `gone <path>` | The file exists, or does not |
| `key <action id or chord>`, `text <text>` | Press a shortcut, or type |
| `press <key>`, `hover <key>`, `drag <key> <dx> <dy>` | Use the pointer on an element. Point at a row with `hover` before you press a button that shows only then |
| `pick <text> <command id>` | Types the text in the command palette and presses the row of that command |
| `shows <key>`, `hides <key>`, `named <key> <glob>`, `marked <key>`, `above <key> <key>` | An element is there, is gone, has a name that the whole glob matches, is the highlighted row, or comes before another. `hides` also holds for a key that never existed, so show the element first |
| `is <key> <state>`, `reads <key> <glob>` | The element has the state, such as `focused`, `checked` or `disabled`, or has a value that the whole glob matches |
| `holds <key> <text>`, `omits <key> <text>` | A name or a value inside the element contains the text, or none does |
| `page <section>`, `unfold <key>` | Opens a section of Settings, or unfolds a folded part |
| `state <slice> <jq filter>` | The filter holds for `bridge state` of that slice, such as `state window '.view == "Home"'` |
| `onscreen <id>`, `relaunch` | The session is on screen. Quit the app and start it again |

- Name a check by what holds for the person or agent, as the reader of a failed
  run needs it.
- A check stands alone after the setup, so that `drive <id> --only "<words>"`
  can run it by itself. It leaves the app as it found it. A variable that one
  check sets is gone in the next.
- Write no sleep. The words about a session's screen, files and `becomes` wait
  up to 15 seconds, and the words about the app up to 5. `WITHIN=<seconds>`
  before a word changes that, except for `shows`, `hides` and `onscreen`. A
  word that does not hold ends its check and prints what it saw. In the setup,
  it ends the run.
- Other things on the instance must not break a check. Match a count as
  `"1 of *"`, not `"1 of 4"`. The palette learns the order of its commands, so
  press the row of a command when its words also find another.
- `bridge`, `wsctl` and plain bash work in a check too. Add a word to
  [`../scripts/words.sh`](../scripts/words.sh) when a second feature needs one,
  and list it above.
- After a failed check the app starts again, so that the next check does not begin
  inside its dialog. When the setup changes the window, do it in a function named
  `opened`, which runs after each new start of the app.
- A failed check means that the map is wrong or that attn is. Find out which.
  Change the check only when attn does what it is meant to do.

## The older form

A feature without a `.drive` file has these sections, in this order:

1. `# <Name>`, then one short paragraph from the user's point of view: what
   the feature is and what it is for. The paragraph may end by naming the
   files that own related behavior.
2. `## Sub-features`: short ids in backticks, one line each.
3. `## How to get to it`, with `### People` and `### Agents` always present.
   Add `### Triggers` only when something starts the feature without anyone
   invoking it.
   - People: shortcuts as the macOS binding with the action id, palette
     command ids, native menus, deep links, controls, where people see and
     steer what agents do, and "Their own shell:" for the verbs they run.
   - Agents: every `attn` verb and subcommand an agent can run for the
     feature, whatever audience the index names, and the prompts attn sends
     the agents it runs. People's "Their own shell:" points at these verbs
     instead of repeating them. A setting the feature only reads through
     `attn settings` may sit under People's own shell alone, with
     [settings.md](settings.md) owning the verb.
   - Write "None." when an audience has no way in, so the gap shows. One
     sentence may follow, saying where that audience sees the feature
     instead.
   - Each way in names its source file once.
4. `## Driving it`: a `Preconditions:` list, then labeled bullets that pair
   one action with an exact command and what you observe: "- **Action.** What
   the person or agent does. Run `<command>`. <What you see>." Chain the
   commands for an action that needs setup, a native action and a read in one
   bullet. Use only the harnesses and conventions above. Cover every way in
   the file documents, and end with a **Proof.** bullet naming what to capture.
5. `## Contexts`: only the contexts below that apply, one bullet each saying
   how the feature behaves under it. A context left out does not apply.
6. `## Tests`: pointers by kind, as paths or scenario ids, and nothing else.
   Leave out a kind with no tests.
   - Wire: a real daemon driven as a protocol client:
     `internal/daemon/*_wire_test.go`, and the other `internal/daemon` tests
     that drive a daemon; and the app's wire tests,
     `native/crates/*/tests/wire/*.rs`.
   - Stack: real processes together: `*_stack_test.go` in any package.
   - Scenario: ids in `app/scripts/real-app-harness/scenarioCatalog.mjs`
     that prove this feature. List a `scenario-*.mjs` script outside the
     catalog by its path, after "outside the catalog".
   - Kernel: package tests that start no daemon, such as a specified
     function's tables or properties.
   - A `scripts/verify-*` bundle sits under the kind of the tests it runs,
     and under Stack when it runs more than one kind.
7. `## Gotchas`: traps that waste or invalidate a run, and what "working but
   wrong" looks like for the feature.

## In both forms

Write from the user's point of view. Name user paths, stable handles, required
state, commands and observable results, never how the code works inside. Only
the older form names source paths, to anchor a way in, a test, or a prompt whose
text a gotcha quotes. Link another feature as `[<id>.md](<id>.md)`. Use the terms in
`docs/internal/glossary.md` and none of the glossary's legacy names in prose.
Exact handles and output are literal. Write a command, flag, id, selector,
JSON key, CLI output or UI label as the product has it, in backticks or
quotes, even when the item carries an older name the glossary lists
(`waiting_input`, `activeLeaf`, `panes`, `runtime_id`, "Close Pane",
"Reopen"). Under Traps or Gotchas, name such a label as working but wrong. Every
command, shortcut id, palette id, verb, path and scenario id must exist at
HEAD.

## Contexts

- **Durability across restarts**: what the feature keeps across app, daemon
  and machine restarts.
- **Linux**: how the feature works where the daemon and CLI run on Linux,
  and its Linux key bindings, which add Ctrl, Shift or Alt where macOS uses
  ⌘. Each file writes its bindings out in full.
- **Outposts**: how the feature behaves when a terminal, delegation or
  notebook lives on an outpost, including while its host is offline.
- **Profiles**: what belongs to one profile, and what another profile cannot
  see.
- **Performance and idle cost**: memory and CPU while idle, repainting, and
  the limits a large garden, ledger or session meets.
- **Harnesses**: how the feature differs across Claude Code, Codex and plugin harnesses.
- **Keyboard and native input**: the keys that reach every action, where
  focus lands, and macOS menu accelerators that can take a key first.
- **Compatibility across versions**: a later version reading today's data
  and talking to agents an earlier version started, and retired commands.
- **Flow**: what changes between queue flow and desktop flow.
- **Accessibility**: what a screen reader hears, and what the accessibility
  tree shows for it: names, roles, and the row a field names as its active
  descendant.

## Features

### Agents and sessions

- [Agent launch](agent-launch.md) (both): Start an agent in a terminal tile, reload it, and close it.
- [Agent state](agent-state.md) (both): See what each agent is doing right now (working, waiting, needs approval…), like a presence status, and why attn shows that state.
- [Ledger](ledger.md) (both): Browse every live and closed session like a chat history, resume a closed session as itself, and keep or forget its conversation.
- [Usage and cost](usage.md) (people): Track tokens, cost, and context-window usage for each session.
- [Harnesses](harnesses.md) (people): Run Claude Code, Codex, and other coding agents as they are, in a terminal or a chat, and add more harnesses with plugins.
- [Shared Codex](shared-codex.md) (people): Run Codex sessions on one shared app-server that attn keeps updated and restarts.

### Attention

- [Attention queue flow](queue-flow.md) (both): attn brings you the next agent that needs attention and moves you on after each prompt, like working an inbox to zero.
- [Sidebar](sidebar.md) (people): See your desktops and agents beside the tiles and go to any of them. The sidebar's shape depends on the flow.
- [Home screen](home.md) (people): A dashboard showing what asks for your attention across agents, along with notifications.
- [Palette](palette.md) (people): Search and run commands, or jump to agents and tiles, from the keyboard, like the VS Code command palette. The palette learns what you pick.

### Desktops and tiles

- [Desktops and tiles](desktops.md) (both): Arrange tiles on separate desktops, like macOS Spaces. Switch and sort desktops, split tiles, and move tiles between desktops.
- [Terminals](terminals.md) (both): Run a shell or a program in a tile, on a real PTY, with scrollback, find, links, and images.
- [Markdown tiles](markdown.md) (both): Open a rendered markdown file in a tile that updates live as the file changes.
- [Notebook](notebook.md) (both): Edit your notebook and daily journal in a tile or fullscreen. The chief keeps the notebook too.
- [In-app browser](browser.md) (both): A browser tile that both you and your agents can open and drive.
- [Annotations](annotations.md) (both): Select text in a live terminal, a markdown tile, a seed tile, an editor tile, or the fullscreen Notebook, comment on it, and send the batch to a session as one message.
- [Callouts](callouts.md) (both): An agent points at part of the app window with short text, like a guided tour.

### Coordination

- [Garden](garden.md) (both): Track work as seeds that agents plant, tend, hand off, and harvest.
- [Delegation](delegation.md) (both): One agent starts another agent on a seed, from any harness to any harness, as a full session you can open and steer.
- [Inbox](inbox.md) (agents): Deliver messages, seed updates, and quick captures to an agent or a mailbox, with a ring that prompts the agent to read them, like a push notification.
- [Asks](asks.md) (both): An agent sends you a question and keeps working. You answer in your own time, and your reply lands in the agent's conversation.
- [Crew](crew.md) (both): Permanent agents that each have a charter and leave a letter for their next session. The chief coordinates the profile.
- [Automations](automations.md) (both): Run a saved prompt or shell command on a schedule or an event, for example to start an agent that you can steer.
- [Quick capture](quick-capture.md) (people): Send a message with attachments to the chief or crew from anywhere using a global shortcut, like macOS Quick Note.

### Code

- [Pull requests](pull-requests.md) (both): Link pull requests to the sessions that opened them and watch each one until it is ready.
- [Worktrees](worktrees.md) (both): Manage the git worktrees that agents work in, creating them for delegations and keeping or sweeping them when the work is done.

### Configuration

- [Settings](settings.md) (both): Manage options through the settings dialog and attn settings, with home settings shared with outposts and machine settings kept per machine.
- [Keyboard shortcuts](shortcuts.md) (people): See every keyboard action in a cheat sheet, and rebind actions in the shortcut editor. Many palette commands have no shortcut.
- [Profiles](profiles.md) (people): Separate your work into isolated worlds where nothing in one profile exists in another.
- [Outposts](outposts.md) (both): Run agents and terminals on other machines and drive them from the home's app.
- [Bots](bots.md) (both): Permanent agents you can message at any time, behind an experimental setting.
- [Modules](modules.md) (both): Luau screens over attn's data in the sidebar or a tile, written and pushed by agents, behind an experimental setting.
- [Machine health](machines.md) (both): Check each machine's load and health word in a tile, a title-bar button, Settings, and `attn machine ls`.
- [Phones](phones.md) (people): Pair a phone to see one profile's agents through the Home Gateway.

### Agent toolkit and operations

- [Agent guidance](agent-guidance.md) (agents): The session instructions, attn map, references, and prompts that attn gives to the agents it runs.
- [Agent tools](agent-tools.md) (agents): Agents call attn through MCP tools instead of the attn CLI.
- [External MCP](external-mcp.md) (both): Pair an external program with one profile to drive its sessions and garden over MCP, behind an experimental setting.
- [Document store](doc-store.md) (agents): Store collections of documents with live queries for agents and plugins.
- [Artifacts](artifacts.md) (agents): Publish a self-contained web page from an agent to the home so an ask can link to it.
- [Vents](vents.md) (agents): Let agents report what got in their way for you to review later, like a bug report.
- [Vision check](vision-check.md) (agents): Ask a model one question about an image.
- [Model calls](model-calls.md) (people): Let a paired program call a model through attn with its own instructions and input, answered by the model call spare when one is waiting. `attn model log` lists every model call attn makes, with its task and cost.
- [Telemetry](telemetry.md) (people): Record attn's own use in an outbox once you turn analytics on, and upload it only if you also turn sharing on.
- [Diagnostics and repair](diagnostics.md) (maintainers): See why attn misbehaves and repair it using logs, incidents, the event bus, and database restore.
- [Instances](instances.md) (maintainers): Run separate named installs of attn so you can develop and test without touching production.
