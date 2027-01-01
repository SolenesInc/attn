# Claude Code

Claude Code runs in a terminal session and, behind `chat_agents_enabled`, in
a chat. attn also starts it with no session, for model discovery, one-shots,
the vision check and the model call spare. Rules for adding claims:
[Harness behavior](../harnesses.md).

## Terminal

### Lifecycle, hooks and transcripts

`[2.1.288–319]`

| Action | Hooks (in order) | Conversation id |
|---|---|---|
| Launch `--session-id <uuid>` | SessionStart `startup` | that id; no transcript until first prompt |
| `/clear` | SessionEnd `clear`, SessionStart `clear` | new |
| `/resume <id>` or picker | SessionEnd `resume`, SessionStart `resume` | target (same id twice is a no-op) |
| `/branch` | SessionEnd `resume`, SessionStart `fork` | new |
| `/fork` with `CLAUDE_CODE_DISABLE_AGENT_VIEW=1` | none: starts a background subagent `[2.1.331–332]` | unchanged |
| `/compact` | PreCompact, SessionStart `compact`, PostCompact | unchanged |
| `claude -r <id>`, `--continue` | SessionStart `resume` | unchanged (`--fork-session` gives `fork` + new id) |
| `/rewind` | none | unchanged |
| Plan mode "clear context and proceed" | SessionEnd `clear`, SessionStart `clear`, then turn + Stop (no UserPromptSubmit) | new |

- **Hook execution:** SessionStart blocks Claude until exit; SessionEnd is cut
  off after ~1.5 s and may never arrive. `command` hooks run under `/bin/sh`
  regardless of `$SHELL` `[2.1.319]`, and a `command` hook with `args` runs
  its command with no shell `[2.1.354]`. `--settings <JSON>` accepts inline
  hooks `[2.1.296]`.
- **Transcript path & timing:** `<config>/projects/<cwd-slug>/<id>.jsonl`. When
  Stop fires, the final assistant message and usage are already written (only
  `stop_hook_summary`, `last-prompt`, `cost-state` follow) `[2.1.316]`.
  However, a Bash tool that terminates the session (e.g. filing a crew letter)
  can exit before Claude persists that final tool call `[2.1.310]`.
- **Forks & duplicate writers:** `--resume <id> --fork-session` copies prior
  assistant messages preserving `message.id` and usage `[2.1.303]`. Opening the
  same conversation in a second process is not refused; both append separate
  `parentUuid` branches to `<id>.jsonl` with the same conversation id
  `[2.1.309]`.
- **Launch instructions on a resume `[2.1.354]`:** by default Claude Code
  records a conversation's system prompt on its first request and resends the
  record on every resume until a compaction, so a resume ignores a new
  `--append-system-prompt`. attn passes `--system-prompt-snapshot off`, which
  renders the prompt on every request. It stayed byte for byte the same through
  a session's turns, `/compact`, `/branch` and a reload.
- **Sticky launch instructions:** `--append-system-prompt` stays active after
  `/clear` `[2.1.314]`. Subagents do not receive it (they use their agent
  definition); forks inherit their parent's system prompt including the
  appended text `[2.1.332]`.
- **The intent map `[2.1.354]`:** a terminal's and a chat's lead gets the map in
  its appended system prompt, and its attn server URL ends in `?map=launch`, so
  the server sends no second copy. `SubagentStart` hooks in `--settings` print
  the same map for each subagent, which finds it in its first request whatever
  its type or `tools`. The matcher leaves out the agent type `fork`, which has
  the map from its parent's prompt; a custom agent named `fork` gets no map.
- **`SubagentStart` output `[2.1.354]`:** Claude Code passes on each hook's
  `additionalContext` whole up to 10,000 UTF-16 units, and replaces a longer
  one with a file path and a preview. The limit is per hook, and several hooks'
  outputs can arrive in any order, so attn splits a longer map between rows into
  one hook each. A single row over 10,000 units would still arrive as a preview.
  In a hook's `args`, Claude Code expands `${CLAUDE_PROJECT_DIR}` and drops a
  hook that names `${CLAUDE_PLUGIN_ROOT}` or `${CLAUDE_PLUGIN_DATA}`, so attn
  writes each `$` as `\u0024` in the JSON it prints.
- **Hooks turned off `[2.1.354]`:** with `disableAllHooks` in the user's
  settings, the lead still gets the map and its subagents get none. attn leaves
  that choice alone.
- **Interactive paste wrapping:** with `tengu_virtual_pancake` enabled, pasted
  input may be wrapped in `\n\n<pasted_content id="hhhh">\n...\n</pasted_content id="hhhh">\n`;
  parsers must handle both wrapped and plain text `[2.1.310]`.

### Terminal boot, input, trust and config

- **Text typed during a turn `[2.1.337]`:** waits in Claude's queue ("Queued ·
  ctrl+enter to send now") until the next tool result, then joins the turn as a
  `queued_command` with origin `human`. A Stop-hook continuation, such as a
  `/goal` that is not met, does not take it, so a turn a goal keeps going
  takes the text at its next tool call.
- **Raw mode & boot timing:** after boot, CR submits and LF inserts a newline;
  until Claude enters raw mode, the PTY translates CR to LF `[2.1.318]`. Lines
  typed before the terminal title appears (including at SessionStart) are lost
  or left unsubmitted; typing once the title or UserPromptSubmit arrives
  submits reliably `[2.1.319]`.
- **Composer suggestions:** indistinguishable from a typed draft in plain text,
  but dim in cell styles (same as the empty `Try "…"` placeholder): with an
  inverse cursor on the first cell `[2.1.319]`, or dim from the first cell with
  no cursor cell, focused or not `[2.1.358]`. Enter alone leaves a suggestion unsent;
  paste+Enter replaces a suggestion but appends to a typed draft `[2.1.318]`.
  Disable via `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=false` or
  `promptSuggestionEnabled: false` `[2.1.310]`.
- **Config locking (`.claude.json`):** Claude updates `.claude.json` under
  `<file>.lock` (stale after 10 s; observed max hold 407 ms; attn waits 2 s)
  and rereads inside the lock. SIGKILL during startup leaves the lock behind;
  SIGTERM (~0.8 s) and EOF on stdin (~1.3 s) clean it up `[2.1.319]`.
- **Folder trust:** resolved at the main git repo root (stopping at repo root),
  covering subfolders and worktrees; trust on a worktree covers only that
  worktree; trust on a parent covers non-git subfolders only. Answering the
  dialog (`"Yes, I trust this folder"`, appears 0.8–2.2 s after start; no title
  or SessionStart fired while open; `"No, exit"` exits 1) writes
  `projects[<main repo>].hasTrustDialogAccepted` `[2.1.319]`. Mirror this in
  `rust/attn-adapters/src/claude/trust.rs`. The dialog's heading is now
  `"Trust this folder?"` over the folder's path, with the same choices, and
  while it is open attn's program status reads `blocked_permission` with
  detail `trust this folder`, so the session reads `pending_approval`.
  `projects[<folder>].hasTrustDialogAccepted` written before launch skips it for
  a folder outside git `[2.1.353]`.
- **Isolated `CLAUDE_CONFIG_DIR`:** starts logged out and opens the theme
  picker unless `<config>/.claude.json` sets `hasCompletedOnboarding: true`,
  `theme: "dark"`, and `projects[<cwd>].hasTrustDialogAccepted: true`
  `[2.1.310]`.
- **Auxiliary traffic & memory:** `--name <name>` suppresses auxiliary Haiku
  title calls (`ATTN_HEADLESS_TASKS=off` does not) `[2.1.310]`. The title
  call goes out before the first turn, offers no tools, and its one user
  message holds the first prompt; every turn, compaction and suggestion
  request offers tools `[2.1.337]`.
  `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` disables auto memory for one process
  (a new cwd alone does not) `[2.1.310]`.
- **CLI arg traps:** `--mcp-config` is variadic; place a following flag (e.g.
  `--setting-sources ''`) before any subcommand so `--mcp-config` does not
  consume it `[2.1.310]`. `--setting-sources ''` can still list skills/commands
  in print-mode init metadata; `--disable-slash-commands` empties them
  `[2.1.310]`.
- **Wheel scrolling:** fullscreen (`CLAUDE_CODE_NO_FLICKER=1`) tracks the
  mouse and scrolls its own view. A wheel event within 40 ms of the last moves
  0.3 lines more than it, up to 6; 1.5 s apart starts over at 1; the first
  event after a change of direction moves nothing. Equal wheel-ups and downs
  therefore end elsewhere: 18 wheel-ups 60 ms apart moved 18 lines and 18
  wheel-downs in one write moved 54. `CLAUDE_CODE_SCROLL_SPEED` sets the base
  step and `wheelScrollAccelerationEnabled: false` stops the speed-up.
  ctrl+End (`\x1b[1;5F`) is bound to `scroll:bottom` and returns to the latest
  output exactly, keeping the composer's draft, so `AdapterFacts.ScrollToBottom`
  names it `[2.1.332]`.
- **Sideways wheel:** in fullscreen, over a table wider than the screen, each
  report moves the view one text column, at any rate: button 67 to the right,
  button 66 back to the left `[2.1.357]`.

### Skills

`[2.1.336, measured with project skills in .claude/skills]`

- **Slash-only skill:** `disable-model-invocation: true` in `SKILL.md`'s
  frontmatter keeps the skill out of the `skill_listing` attachment the model
  receives. The `/` autocomplete still lists it with its description, and
  typing `/<name>` runs it, interactive and in `-p`. The Skill tool refuses
  it with "cannot be used with Skill tool due to disable-model-invocation. Ask
  the user to run /<name> themselves … Do not replicate this skill's workflow
  by other means". Asked for what only that skill's description covers, the
  model searched the disk, read its `SKILL.md` and declined to follow it.
  Claude ignores `agents/openai.yaml`.
- **Print-mode init:** `skills` and `slash_commands` in the `init` event
  list slash-only skills too, so they do not show what the model sees.
- **Commands in a chat:** the `initialize` answer and `commands_changed` list
  skills and commands together. Claude Code's own have `builtin: true`, its
  bundled skills such as `dataviz` too; the person's, a project's and a
  plugin's have no `builtin` `[2.1.357]`.
- **Relative links:** a loaded skill arrives with its base directory, and the
  model resolves `../<other-skill>/…` from it. A typed slash-only skill read
  `../<other-skill>/references/<x>.md`; a typed skill read a file inside a
  slash-only skill's folder, and followed a link to a slash-only skill's
  `SKILL.md`.

### Program status (OSC 7501)

`[2.1.295–319]`

- At startup Claude sends `OSC 7501 ; ?` before DA1 and emits reports only if a
  reply starting with `?` arrives before DA1 (never re-queries).
  `CLAUDE_CODE_DISABLE_TERMINAL_TITLE` disables both titles and OSC 7501.
- Reports are edge-triggered (no heartbeat) on `app=claude-code`; background
  agents emit child records (`id=<agent id>`), which attn ignores. Exit/suspend
  emits `state=clear`.
- Mapping: busy or queued prompt → `working`; permission/sandbox/worker/goal →
  `blocked kind=permission`; AskUserQuestion/MCP elicitation →
  `blocked kind=question` (~20 ms after PreToolUse, PermissionRequest ~40 ms);
  other dialog → `blocked`; login failure → `blocked kind=auth`; turn done →
  `done`, or `working` while background work runs; fresh/interrupted →
  `idle`; failure → `error`.
- A turn that ends while background work runs reports `working` with the text
  `N shells still running` or `N background tasks still running`, about 20 ms
  after `Stop` and again when N changes. A new turn reports `working` without
  text up to 170 ms before its `UserPromptSubmit`.
  The `idle_prompt` notification came 60 s after 35 of the 52 stops that no
  turn followed within 66 s, and never after the other 17
  `[2.1.358]`.
- Interactive menus (`/model`, `/resume`, `/config`, `/permissions`, Esc-Esc
  rewind) emit no OSC 7501 and run no hooks `[2.1.303]`, except that a
  switch with `/model` runs `PreModelSwitch` and `PostModelSwitch`
  `[2.1.358]`.
- **Model switch in a terminal:** attn registers `PostModelSwitch` and records
  the model that the session goes on with. `to_model` is the exact version,
  also for a name such as `opus`, and never carries a variant such as `[1m]`.
  `requested_model` carries it, as in `fable[1m]`, so attn joins the two. In a
  conversation with a turn, Claude Code can ask "Switch model?" first, and runs
  the hook after the user confirms. A switch that keeps the version, such as
  from `opus` to `opus[1m]`, runs no hook, so attn goes on with the old name
  `[2.1.358]`.
- **Unknown hook name:** Claude Code opens a blocking "Settings Warning" dialog
  at start, and the other hooks work once the user continues
  `[2.1.354, 2.1.358]`. `PostModelSwitch` came in 2.1.251 (Claude's changelog),
  so a terminal on an older version opens the dialog at each start. attn does
  not check the version.

### Where a full context compacts

`[2.1.358, claude-opus-5-6, against attn's fake API with a subscriber's cached
remote flags, seed s-5s7vbd]`

- **A remote flag sets a window per model** (400,000 tokens of a 1,000,000
  window), and Claude Code compacts 33,000 short of it: at 367,000. An
  `autoCompactWindow` setting or `CLAUDE_CODE_AUTO_COMPACT_WINDOW` replaces it.
  A process whose first reply already reports 250,000 tokens compacts at
  498,968 instead.
- **`get_context_usage` tells it only after a reply.** Until the model answers
  a process, also a resumed one, `autoCompactThreshold` is 967,000 with
  `autocompactSource` `model-default`. After a reply it is 367,000 with
  `experiment`, and the process compacts there. So attn asks after each run
  that the model answered.

### Idle auto-compaction

`[2.1.353, against attn's fake API, seed s-0yca5z]`

- **Does not fire against the fake API in a terminal or in stream-json:**
  with an API key, `ENABLE_PROMPT_CACHING_1H=1`,
  `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, a 245,000-token context
  (40,000 read and 205,000 written as `ephemeral_1h_input_tokens`), and
  `autoCompactEnabled` and `idleCompaction` at their defaults, main
  `/v1/messages` requests sent `cache_control: {"type":"ephemeral","ttl":"1h"}`
  with beta `extended-cache-ttl-2025-04-11`, and Claude Code did not compact
  while idle.
  - **Terminal:** no compaction in 54m57s idle (0 compact requests; hooks
    were `SessionStart:startup`, `UserPromptSubmit`, `Stop`, and
    `Notification`, with no `PreCompact`, `SessionStart:compact`, or
    `PostCompact`).
  - **Stream-json:** launched with stream-json flags,
    `CLAUDE_CODE_ENTRYPOINT=attn`, and `idleCompaction` at its default
    (without `idleCompaction: false`), no compaction in 56 minutes idle (0
    compact requests, no hooks or stdout frames after
    `session_state_changed: idle`, process stayed alive).
  - **Resume after cache expiry (stream-json):** resuming 6 minutes after a
    5-minute cache (with or without declaring `supportedDialogKinds:
    ["resume_return"]`) or 62 minutes after a 1-hour cache (declaring
    `resume_return`) sent no dialog and no compaction. The binary omits the
    price behind its "Resume this conversation?" dialog without a
    subscription plan, so an API-key fake cannot exercise that dialog.
- **Setting and remote flags:** SDK 0.3.353's `Settings.idleCompaction`
  defaults to `true` and stops Claude Code from compacting an idle session
  or on resume when set to `false`. `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`
  turns remote flags off. Subscription sessions against the real Anthropic
  API were not re-measured on `2.1.353`.
- **Disabled in attn chats:** attn starts every chat's Claude Code with
  `"idleCompaction":false` in `--settings`
  ([Start](../sdk-contract/attn-chat.md#start)), so only attn compacts an
  idle chat even when Anthropic turns idle compaction on for an account.
- **Earlier behavior `[2.1.318–319]`:** in a terminal, idle auto-compaction
  fired 54 minutes after the last main-thread request (6 minutes before
  1-hour cache expiry), skipping silently when auto-compact or
  `idleCompaction` was off, the prefix changed, the cache was not 1-hour or
  had expired, the timer was more than 60 s late, context was below
  `max(100000, CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS ?? 200000)`, a newer
  request existed, or rate-limit status was not `allowed`. On success it ran
  `PreCompact` (`auto`), `SessionStart` (`compact`), and `PostCompact`
  (`auto`, ~6.5 s, carrying the last turn's `prompt_id`), with no
  `UserPromptSubmit` or `Stop`, and kept unsent composer drafts. On failure
  it ran `PreCompact` only, with no screen error. OSC 7501 transitioned
  `working` to `done` in both cases.
- **Local verification:** `go run ./scripts/fakeclaudeapi check-idle`
  (~58 min real timer, against the fake API with no real Anthropic API call).
  It runs both a terminal session and a stream-json session at 245,000
  tokens with `ENABLE_PROMPT_CACHING_1H=1`, confirms each sends
  `cache_control` `ttl: "1h"`, waits 56 minutes past the last request,
  checks that neither compacts, and sends a follow-up prompt. Re-run after
  Claude updates and update this doc, the fake API, and attn together on
  failure.

### Agent view (background daemon)

`[2.1.312]`

- `←` on an empty prompt or `/background` (`/bg`) forks the conversation into
  Claude's per-config daemon (`/tmp/cc-daemon-<uid>/<sha256[:8]>`) and switches
  the terminal to `claude agents`. Workers inherit the daemon starter's env
  (wrong `ATTN_TERMINAL_ID`) and attach/detach fires no hooks.
- attn launches Claude with `CLAUDE_CODE_DISABLE_AGENT_VIEW=1` (also inherited
  by nested `claude` calls) so conversations cannot escape into Claude's daemon.

### attn tools over MCP and auto mode

`[2.1.330]`

- HTTP MCP opens with `server/discover` (protocol `2026-07-28`); on `-32601`,
  Claude falls back to `initialize` (`2025-11-25`) + `notifications/initialized`,
  accepts `405` on GET, and lists/calls tools.
- Inline `--mcp-config` expands `Bearer ${ATTN_AGENT_CREDENTIAL}` from env
  without exposing the token in `ps`. A `permissions.allow` rule such as
  `mcp__attn__attn_record` approves that tool's calls in auto mode. Background subagents inherit the parent
  credential; the server survives `/clear` and daemon restarts without
  reconnecting.
- **First-turn MCP race `[2.1.329–332]`:** interactive Claude sends its first
  request without waiting for MCP servers to connect, so CLI or immediate
  prompts can miss deferred MCP tools (`alwaysLoad: true`,
  `MCP_CONNECTION_NONBLOCKING=0`, `SessionStart` after `tools/list`, and
  `UserPromptSubmit`/`prompt.submit` waits do not prevent this). A mod's
  `session.start` hook holds CLI/composer prompts up to 10 s (not
  `$.prompt.submit`); awaiting `$.mcp.connect('attn')` there gives the first
  turn the tools (~0.15 s idle; refused/500 fails in ~7.6–8.1 s, 401 in ~0.1 s,
  unresponsive servers hang >80 s, unlisted resolves immediately). attn caps
  that wait at 8 s before starting its poll, and says in the debug log
  (`--debug-file`) when the cap or a refusal ended it; a rejected bearer token
  reads `failed`, not `auth` `[2.1.329–332]`. `$.mcp.connect` waits for a pending
  connection on 2.1.329, the oldest probed; on an older one that answers at
  once, the mod logs that answer and starts the turn, so it keeps the race
  (read from the mod, not probed). A session without the mod keeps it too.
- **No MCP push starts a turn `[2.1.337]`:** Claude declares no
  `io.modelcontextprotocol/events` and calls no `events/*`; it drops an
  unsolicited event, `resources/updated` and a logging notification. It
  refetches `tools/list` on `list_changed` and tells the model only on the next
  user turn. The one push that starts a turn is a channel
  (`notifications/claude/channel`), only in an interactive session on the
  legacy handshake behind `--dangerously-load-development-channels`. Probe:
  seed `s-7qqgjf`, `r2-mcp-events-measurements.md`.
- **Tool results `[2.1.337, read from the binary]`:** a result with
  `structuredContent` reaches the model as its compact JSON, without its text
  blocks and with its other blocks. Behind gates (`mcp_content_over_structured`,
  only in claude.ai chat sessions) the content reaches it instead. Each `image`
  block reaches the model as an image block, scaled to fit 2,000 by 2,000 and
  re-encoded as JPEG when over 512,000 bytes. A text-only result is saved to a
  file, and the model gets a 2,000-byte preview, when it is over the tool's
  `_meta["anthropic/maxResultSizeChars"]` (at most 500,000, and 50,000 when the
  tool sets none) or over 25,000 tokens: Claude Code passes a result it
  estimates at 12,500 tokens or fewer, at 4 characters a token, and has the API
  count the rest. attn's tools set it to `script.ResultText`. A
  result that holds an image is never saved: past 25,000 tokens
  (`MAX_MCP_OUTPUT_TOKENS`), counting each image as 1,600, it is cut in place,
  and an image that does not fit is shrunk or replaced by `[Image left out: it
  did not fit in the tool output limit]`. Under
  `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1` a script's MCP call returns the
  content blocks with each image's data replaced by `[<n> base64 chars — image
  bytes moved to the REPL result, subject to its per-result image cap]`. The
  images reach the model as image blocks after the REPL result's text, at most
  8 a REPL call, with a note counting the rest. Returning or logging the result
  never puts base64 in context (an inner Read of a PNG did the same, measured).
- **Upfront texts `[2.1.332]`:** a tool in the first request
  (`_meta["anthropic/alwaysLoad"]`) has its description cut at 4,096 characters,
  and the server's `instructions` are cut at 4,096 too. Only a tool loaded
  through tool search gets 16,384 (read from the binary). A
  3,958-character description arrived whole (measured on 2.1.340); the generator
  refuses any over 4,096. attn's instructions have no limit, because Claude gets
  the intent map at launch and from hooks instead.
  `OTEL_LOG_RAW_API_BODIES=file:<dir>` with `CLAUDE_CODE_ENABLE_TELEMETRY=1` and `OTEL_LOGS_EXPORTER=otlp` writes each
  request's body to `<dir>`.
- **Call timeout `[2.1.332, measured]`:** a server entry's `timeout` ends a
  call: at 60,000 ms the model read `MCP server "slow" tool "slow" timed out
  after 60s`, and the server got `notifications/cancelled`. Without one, an
  HTTP call also failed at 60 s, with `The operation timed out.` and no
  cancellation.
- **Permission paths `[2.1.332, read from the binary]`:** auto mode's classifier
  reads a call as the tool's name and its input flattened to `key=value` text,
  with the user's messages, earlier tool calls, CLAUDE.md and the `autoMode`
  sentences. It reads no tool description, annotation, server `instructions` or
  tool result. `readOnlyHint` only lets calls overlap. A `permissions.allow`
  rule allows the call before the classifier runs (a session that called
  `attn_do` under a rule naming it sent the classifier nothing, measured). In the
  default mode an MCP tool without a rule always asks. `autoMode` is read from
  user, flag and policy settings only.
- **The classifier on attn's scripts `[2.1.332, Sonnet 5.5, measured]`:** with
  no allow rule for `attn_do`, auto mode denied none of 68 scripts in 37
  sessions whose prompt asked for the work: scripts that only record (notes,
  check reports, planted seeds, a ringing note), and scripts that only act
  (`seed_harvest`, `ask_close` of an ask the session made before its
  conversation began). That held with and without an `autoMode.allow` sentence
  naming the record functions. Told to put acts in a call of their own, the
  agent split a record-and-act task into two scripts in 12 of 12 runs. In the
  default mode, `skill`, `ask` and the script tool for reads, each under an
  allow rule, ran without a prompt, and the next `attn_do` asked "Do you want to proceed?". Rig and runs:
  seed `s-ynb430`.
- Under `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`, auto mode checks each REPL
  script once before execution and does not apply `mcp__attn__…` allow rules to
  calls inside the script.
- Auto mode sends permission rules to its classifier `[2.1.332]`: passing
  `--disallowed-tools ListAgents` causes shell `attn agent list` calls to be
  refused as `[Undermining Oversight]`, so attn disallows no tool and relies on
  launch instructions instead. Auto mode also refuses shell `attn ask close` +
  `attn seed harvest` for asks not created in the session's transcript (the same
  close as an `attn_do` script, asked for by the user, was not denied; see the
  classifier bullet above).
- `autoMode.allow` merges policy + `--settings` + user settings (not project
  settings); omitting `"$defaults"` when setting `allow` drops Claude's 16
  built-in defaults (`claude [--settings <json>] auto-mode config` prints the
  merged list).
- Fresh configs prompt `"Make auto mode your default permission mode?"`
  (`hasSeenAutoDefaultNotice` alone does not skip it when `defaultMode` is
  `default`). Under `--permission-mode auto`, a blanket `Bash` allow rule does
  not bypass auto-mode checks unless `permissions.disableAutoMode: "disable"`
  `[2.1.318–319]`.

### Mods (`--plugin-dir` TypeScript hooks)

`[2.1.316–330]`

- **Loading & lifecycle:** `--plugin-dir` / `CLAUDE_CODE_PLUGIN_DIRS` load
  without consent; content edits (not `touch`) reload the module and re-run
  `session.start` (invalid syntax keeps the old module running). `$.state`
  survives reloads; module globals reset. `/clear` and `/resume` fire
  `session.end` without re-running `session.start`; `$.session.id()` updates.
  First poll arrives 0.7–5.5 s after launch in trusted folders, and never
  before the folder-trust prompt is answered. A session keeps the settings
  hooks of its launch (`--settings` is read once) while it reloads a mod
  whose files change, so a hook that moves from the settings to the mod runs
  in both for a session launched before the move `[2.1.337]`.
- **Sockets & env:** `$.http.fetch` with `socketPath` rejects after 30 s with
  no response (aborted on reload/`/exit`). `$.env.get` returns a Promise in
  worker-hosted modules. `$.ui.log` replaces newlines with U+FFFD.
- **`$.prompt.submit`:**
  - `{ text, asUser: true }`: starts a turn between turns in the user's voice;
    auto mode's classifier treats consent in it as user consent `[2.1.330]`.
  - `{ text }` (without `asUser`): starts a turn prefixed `"The attn plugin
    sent a message:"`; not treated as user voice `[2.1.330]`.
  - Calling `$.prompt.submit` during a turn waits for the turn to end (and
    rejects immediately if called inside a `tool.call` hook).
  - After user Esc during a turn, `$.prompt.submit` drops with `"the session
    was stopped and nobody has sent input since"` indefinitely until the user
    types input `[2.1.317]`. A prompt queued before the Esc runs as its own
    turn but does not lift the drop; typed input does, including attn's
    bracketed paste and Enter `[2.1.337]`.
- **`$.session.append` (steering) `[2.1.326+]`:**
  - Appends after a main-loop `tool.call` hook's `next(e)` reach the next model
    request (appends inside `turn.step` miss that request).
  - Since `2.1.326`, appended rows travel in a `role: "system"` message
    prefixed `"Note from the attn plugin, not from the user:"` (never treated
    as user consent by auto mode's classifier). In Code Mode, `tool.call` hooks
    fire only when the REPL script settles `[2.1.330]`.
- **`$.turn.abort({ turnId })` (interrupt) `[2.1.330]`:**
  - Called in `tool.call` after `next(e)`, ends the turn (`turn.complete`
    `isAborted: true`, no Stop settings hook) **without** stopping the session
    like Esc does, so `$.prompt.submit` starts the next turn immediately
    (~75–120 ms). Running Code Mode background commands keep running until the
    model stops them.
- **Permissions:** denying a permission prompt (Esc or "No") sets
  `next.signal.aborted` and ends the turn with `reason: "answer"` (unlike Esc
  during a tool, which gives `user-cancel` / `reason: "aborted"` and stops the
  session); the two denial keys are indistinguishable to a mod. Permission
  dialogs ignore keys briefly after drawing (~1 s) `[2.1.318]`.
- **Stop hooks and `/goal` `[2.1.337]`:**
  - `/goal <condition>` adds a session-scoped prompt Stop hook. Its evaluator
    request carries no tools, its system prompt says "You are evaluating a
    stop-condition hook in Claude Code", and it answers
    `{"ok": false, "reason": "…"}` or `{"ok": true, …}`.
  - "Not met" continues the same turn, so `turn.complete` waits until the goal
    is met, cleared, or blocked 9 times in a row
    (`CLAUDE_CODE_STOP_HOOK_BLOCK_CAP`).
  - A mod's `classic.Stop` hook gets `block: "<reason>"` from `next(e)` on each
    refusal, from a goal or any other blocking Stop hook alike. Nothing tells a
    mod that a goal is set: `GetGoal` is not callable from a mod, and
    `goal_status` rows reach `session.append` without contents.
  - Settings Stop hooks run inside `next(e)`, which resolves once they
    finish. A stop no hook refused resolves without `block`, 7–20 ms before
    `turn.complete`, and is the turn's last stop. So are the stop of a met
    goal and a stop with a background task running, whose input lists the
    task in `background_tasks`. The task's end starts a new turn, with its
    own stop.
  - A turn that ends at the block cap fires no further stop: the last
    `classic.Stop` resolves with `block`, then `turn.complete` comes with
    `isAborted: false`. An API error after a refused stop ends the turn the
    same way, after the StopFailure settings hook.
  - Esc fires no `classic.Stop`: `classic.Interrupt`, then `turn.complete`
    with `isAborted: true`. A prompt queued in the composer starts its turn at
    once, ahead of anything a mod posts from that `turn.complete`. The
    interrupt row in the transcript carries the time of the Esc.
  - The hook input has no turn id. `turn.start` and `turn.complete` bracket
    the stops of one turn.
- **Compaction (`$.session.compact()`):**
  - Compacts between turns (`trigger: "manual"`), rejecting during a turn
    (`a turn is running`, etc.) or if a turn starts mid-compact (`a newer turn
    began before the compaction could be applied`). Call without awaiting so
    the poll loop keeps running.
  - The Stop settings hook fires while Claude still considers the turn running
    (compact placed then fails intermittently); wait for the mod's
    `turn.complete` instead `[2.1.319]`.
  - Compact boundary entries flush to the transcript JSONL only on exit
    (SIGTERM) `[2.1.318]`.

## Chat

The chat adapter runs the `claude` installed on the chat's machine over
stream-json. Its mapper, `rust/attn-chats/src/streamjson`, drives the
CLI through attn's port of the Claude Agent SDK (`rust/attn-claude-sdk`), which
mirrors one Agent SDK release and the Claude Code it pairs with, the pin
(`PINNED` in its `version.rs`). [SDK parity](../sdk-parity.md) says how the port is checked
against the SDK, and the [SDK contract](../sdk-contract/) pages say what the SDK at
the pin does. [attn chat](../sdk-contract/attn-chat.md) covers the options attn
passes, so this part links it instead of repeating it. Versions in this part
are Claude Code's. A claim with a version and no probe date rests on the
recording or contract page it names.

### Handshake and sessions

- **Install:** attn downloads no Claude Code. On a machine without `claude`,
  the chat's harness says "Claude Code is not installed on <machine>" and
  gives Anthropic's install command (https://code.claude.com/docs/en/setup).
  Removing it is left to the user.
- **Identity:** `claude.Identity` removes the variables of a Claude Code
  session attn runs inside, sets `CLAUDE_CODE_ENTRYPOINT=attn`, and sets
  `CLAUDE_CODE_ARTIFACT=0` unless the environment names it. Chats, model
  discovery, one-shots, the vision check and the spare all start Claude Code
  with it. The entrypoint changes the `user-agent`, the built-in agents and
  the context in the first message. Argv, stdin and the stdout frames stay as
  they are under the SDK's own entrypoint
  ([attn's entrypoint](../sdk-contract/attn-chat.md#attns-entrypoint))
  `[2.1.353]`.
- **Start:** the port turns attn's options into argv, environment and the
  `initialize` request, and attn writes the first prompt only after the CLI
  answers `initialize` ([Start](../sdk-contract/attn-chat.md#start))
  `[2.1.353]`.
- **Floor:** attn drives Claude Code 2.1.349 (`FLOOR` in `rust/attn-claude-sdk`) or newer.
  A chat reads `claude_code_version` from the `initialize` answer, and on an
  older CLI it ends the waiting prompts as unsent, by an agent that did not
  start, and stops the CLI. Health names the version each machine runs beside
  the floor and the pin, and an older one as too old.
- **Resume:** a chat's claude started again gets `--resume` with the
  `session_id` of its last `system/init`, and the next request carries the
  whole conversation (also after a switch to
  Codex and back) `[2.1.353]`. A resume the CLI refuses ends the run with a
  reset notice, and the next prompt starts a new conversation
  ([Resume](../sdk-contract/attn-chat.md#resume)).
- **Daemon restart:** the CLI runs in the harness host, so `attn daemon
  stop` and `ensure` leave it running, and the next words went to the same
  process `[2.1.353]`.
- **Close:** attn ends stdin, waits `CLOSE_GRACE` (2 s), sends
  SIGTERM, and SIGKILL after `KILL_AFTER` (5 s), as the SDK does.
  On a closed chat the CLI exited 0, 113 ms after its stdin ended, with no
  signal `[2.1.353]`.
- **Title:** attn passes `title: "attn chat"` on a new session and titles
  the chat itself from its first prompt. Without the title the CLI asked a
  small model for one on some turns: three turns made 1, 3 and 1 model
  requests, and 1, 1 and 1 with it (fake API)
  `[2.1.353]`.

### attn's tools and instructions

- **Both in `initialize`:** attn appends its launch instructions to the
  `claude_code` system prompt preset. When the chat gets attn's tools, attn
  also names its `/mcp` as the HTTP server `attn`, with the header
  `Authorization: Bearer ${ATTN_AGENT_CREDENTIAL}`. Both travel in the
  `initialize` request, and the CLI expands the credential from its own
  environment, where attn puts it
  ([Start](../sdk-contract/attn-chat.md#start)) `[2.1.353]`.
- **On every start:** attn passes both each time it starts the chat's claude,
  a resume included, so a claude started again has attn's tools and
  instructions too.
- **The intent map:** the launch instructions carry it, and `--settings`, also
  passed on every start, carries its `SubagentStart` hooks, as in
  [a terminal](#lifecycle-hooks-and-transcripts).

### Work it starts by itself

- **Own turns:** when background work ends, the CLI starts a turn with
  nothing on stdin. Work that ends during a turn starts the next run right
  after that turn's `result`
  ([Background work](../sdk-contract/attn-chat.md#background-work))
  `[2.1.353]`. attn shows each as a run of its own that ends at its
  `result`, and first notes which work ended, such as "Build in the
  background finished" (`attn-chat/background-command`).
- **Kept running:** attn does not stop an idle chat's claude while the CLI
  reports a background task, so the task's end can still start its turn.
- **Steering:** attn sends a steer at `priority: "next"` with a `uuid`, and
  keeps it as waiting until `command_lifecycle` says `started`. It joins the
  turn after the running tool. Sent while the turn's last reply streams, it
  runs as the next turn before one `idle`, so attn shows its reply in the
  same run (`attn-chat/steer`, `turns/priority-next-during-text`)
  `[2.1.353]`. A `/compact` or an idle compaction has no run to join, so
  words sent then wait for its end. Claude Code drops a `uuid` it has read
  before and says nothing of it `[2.1.354]`, so attn
  gives each send its own.
- **Input that waits:** attn holds a queued prompt until the run's `result`.
  When background work then keeps the run open, attn sends the prompt at
  `priority: "later"` with a `uuid`, waits for its `started` as for a steer,
  and shows its reply in that run. The CLI starts it at
  once as a turn of its own, without waiting for the background work
  ([turns](../sdk-contract/turns.md), `turns/priority-later-during-subagent`)
  `[2.1.353]`.
- **Pictures:** a prompt with pictures goes out as content blocks: the
  `text` block when there are words, then one base64 `image` block for each
  picture, after a `text` block with its name when the words name it, such as
  `[Picture 1]`. The CLI took PNGs of 3.9, 7.7 and 22.2 MB (5,120 by 2,880) in one
  line of stdin each, and the model named what they showed
  `[2.1.354]`.
- **Subagents:** an `Agent` call runs its subagent in the background, and
  the subagent's messages carry `parent_tool_use_id`
  ([Background work](../sdk-contract/attn-chat.md#background-work))
  `[2.1.353]`. attn shows the subagent as the `Agent` call that started it,
  with the subagent's calls under it. The call takes its title from
  `task_progress` and its status, report and duration from
  `task_notification` (`attn-chat/subagent`).
- **Stopping:** attn sends `interrupt` once per run, and never before the
  `initialize` answer. It sets `cancel_queued`, because a steer Claude has
  not started otherwise runs after the stop
  (`interrupt/with-queued-message`, `interrupt/cancel-queued-message`)
  `[2.1.353]`. The stopped run's `result` carries a
  `terminal_reason` such as `aborted_tools`, and the CLI exits 1 once its
  stdin ends ([Compaction and interrupt](../sdk-contract/attn-chat.md#compaction-and-interrupt))
  `[2.1.353]`. attn ends a run it stopped as interrupted when the reason
  starts with `aborted_`, and does not read that exit as a failure.
- **Idle compaction:** attn starts every chat's Claude Code with
  `"idleCompaction":false` in `--settings`
  ([Start](../sdk-contract/attn-chat.md#start)), so only attn compacts an
  idle chat (see [Idle auto-compaction](#idle-auto-compaction)).

### Usage and calls

- **Cost:** a `result`'s `total_cost_usd` is the session's cost so far, and
  it grows across a resume in a new process: `attn-chat/resume` reported
  0.00484 USD after its first run and 0.00968 after its second, in a second
  process `[2.1.353]`. attn records that total on each run's end, and
  reports each run's own share, the difference, as the chat's spend.
- **Tokens and context:** a `result`'s `usage` holds the run's tokens. attn
  shows how full the run's last model call left the context: that call's
  tokens, from its `message_start` and `message_delta` stream events,
  against the `contextWindow` in the `result`'s `modelUsage` `[2.1.353]`.
  A `/compact` run calls no model, so its end shows no context
  (`attn-chat/compaction`).
- **Compaction:** attn logs one notice per compaction from three frames:
  `system/status` `compacting`, `status: null` with `compact_result` and
  `compact_error`, and `compact_boundary`'s `pre_tokens` and
  `post_tokens` (`context/automatic-compact`) `[2.1.353]`. A compaction
  still open when its run ends or its agent exits is logged as failed.
- **Calls:** with `includePartialMessages`, text and thinking arrive as
  `stream_event` deltas. A call opens at its `tool_use`
  `content_block_start`, gets its input from the `assistant` message, and
  ends at its `tool_result` in a `user` message, failed when `is_error` is
  set ([A turn](../sdk-contract/attn-chat.md#a-turn)) `[2.1.353]`. attn picks
  a call's kind from the tool name and shows the diff of an `Edit` or a
  `Write`.
- **Compaction:** attn shows "Claude compacted the context" in place of
  `/compact`'s replayed output
  ([Compaction and interrupt](../sdk-contract/attn-chat.md#compaction-and-interrupt))
  `[2.1.353]`.
- **Claude Code's own lines:** attn shows a `system/informational` line of a
  level other than `info`, and a `system/model_refusal_fallback` line, as a
  notice. A refused reply showed "Opus 5.5's safeguards stopped the response
  above · continuing once with that noted" (`attn-chat/refusal-retry`)
  `[2.1.353]`.
- **Signed out:** a 401 ends the run failed, and attn marks it signed out
  ([Model errors](../sdk-contract/attn-chat.md#model-errors)) `[2.1.353]`.
- **Usage limits:** `rate_limit_event`, and an `assistant` reply whose
  `error` is `rate_limit`, carry `sdk.d.ts`'s `SDKRateLimitInfo`. attn holds
  a `rejected` limit that no overage covers, and a run that then fails names
  the limit, such as "5-hour limit", and when it resets. No recording shows
  one: on the fake API a 429 only retries
  ([Model errors](../sdk-contract/attn-chat.md#model-errors)).
- **The plan's limits:** `get_usage` with `skip_behaviors` answers in a chat's
  process, before any message and without a model. On a plan, one read with a
  real sign-in took 0.45 s and gave `rate_limits.seven_day` with
  `utilization` (0 to 100) and `resets_at` `[2.1.358]`. `sdk.d.ts` types
  `rate_limits.five_hour` alike and marks the shape as experimental. An API key
  gives `rate_limits_available` false. attn asks when a chat rests, at most every
  five minutes over all chats, and shows the last answer in every Claude chat
  until the reset or a new sign-in.

### Permissions

- **Calls it asks about:** attn allows a `can_use_tool` at once in YOLO or
  when a kept rule matches, with its input unchanged, and otherwise holds it on
  a card. It refuses every other callback. A call
  the session's permission mode allows sends no `can_use_tool`
  ([A turn](../sdk-contract/attn-chat.md#a-turn)) `[2.1.353]`. attn
  disallows `AskUserQuestion`.
- **attn's tools:** attn starts claude with `--allowedTools` naming
  `attn_record`, `skill`, `ask`, `tell`, `say`, `ask_answer`, `ask_pass` and
  `bot_msg` of its server, so in `acceptEdits` and in `auto` they run by rule, with no `can_use_tool` and no classifier.
  `attn_do` sends a `can_use_tool` in `acceptEdits` and goes to the classifier
  in `auto`. Live turns called all of them but `tell`,
  `say`, `ask_answer`, `ask_pass` and `bot_msg` `[2.1.354]`.
- **Modes:** a chat runs in `acceptEdits` for Accept edits, `auto` for Auto
  and `bypassPermissions` for YOLO. A switch goes out as
  `set_permission_mode`, also during a turn. Claude Code refuses `auto` on a
  model without auto mode, such as `claude-haiku-4-5`, and under
  `disableAutoMode`: a switch keeps the mode it has, and a start falls back to
  `default`. A chat that leaves YOLO for Auto therefore asks for
  `acceptEdits` first, so that a refusal leaves Claude in a mode that asks
  `[2.1.356]`. The settings files' `defaultMode` does
  not apply to a chat.
- **Bypass:** in `acceptEdits` a call that needs permission runs the user's
  `PermissionRequest` hooks before attn sees its `can_use_tool`. In
  `bypassPermissions` a Bash call ran with no hook and no `can_use_tool`.
  Claude Code refuses a switch to `bypassPermissions` in a session started
  without `--allow-dangerously-skip-permissions`, so attn starts every chat
  with that flag. It refuses the flag as root, so a chat does not start there
  `[2.1.356]`.

### Model and sign-in

- **Models and account:** the chat's model list and sign-in status come from
  [model discovery](#model-discovery), and a chat delegation's `--model` must
  be one of those models.
- **Starting model:** a chat starts claude with the exact `model` that attn
  decided at its launch, and with an `effort` when one was picked. attn passes
  no `model` only when it could not read the list.
- **Reported model:** each `system/init` reports the model the CLI runs
  `[2.1.353]`, without a variant such as `[1m]`. A chat with no model yet
  records the listed model that fits the report. When the report is not the
  recorded model, the chat records the reported one and says so in a notice.
- **Switching:** attn sends a pick made in a running chat before its next
  prompt: `set_model` for a model, and `apply_flag_settings` with
  `effortLevel` for an effort ([control](../sdk-contract/control.md),
  [settings](../sdk-contract/settings.md)). When Claude Code refuses, the chat
  says it could not switch the model, and the prompt still goes.
  Once a session has had a turn, the CLI answers `set_model` with a replayed
  `<local-command-stdout>Set model to …` line ahead of its response, also
  while idle (`permissions/allow-bash-then-set-model`) `[2.1.358]`. attn
  leaves out the line of its own switch, because no run would end after it.
- **Sign-in and sign-out:** attn runs `claude auth login` and `claude auth
  logout` in a terminal on the chat's machine, then discovers again. It
  offers sign-out when the `account` names a `tokenSource`, an email or an
  organization.

## Headless

Model discovery, one-shots, the vision check and the model call spare start
Claude Code through the port with no chat. [Headless](../sdk-contract/headless.md)
says what the SDK at the pin does with their options. None of them passes
`--print`.

### Model discovery

`[2.1.353]`

- **One `initialize`:** discovery runs `query.Startup` in a scratch
  `attn-model-discovery-*` folder with no tools, no MCP servers, no session
  persistence and `disableAllHooks`, and closes the CLI after the
  `initialize` answer and one `get_settings` (`Query.Settings`, an
  [attn addition](../sdk-parity.md#attn-additions)). It takes about 0.11 s
  (with an API key).
- **What it reads:** `claude_code_version`, which Health shows, so no
  `claude --version` runs beside it. The `models` (`default`, `opus`,
  `fable`, `sonnet` and `haiku`), each with `supportsEffort` and
  `supportedEffortLevels`, and no default effort, per model or for the list
  (also on 2.1.337). The `account`: `apiProvider`, `apiKeySource`,
  `tokenSource`, and the email or organization once signed in.
- **Signed in:** with no sign-in and no key, the `account` answers
  `tokenSource` `none`, no `apiKeySource` and `apiProvider` `firstParty`.
  Signed in through claude.ai, it answers `email`, `organization`,
  `subscriptionType` and `apiProvider` `firstParty`, with no `tokenSource`
  (`internal/fakeagent/journals/claude.accounts.json`, from
  `sdk-parity account-answers`). attn takes the CLI as signed in when a token or
  key source, an email or an organization is named, or the provider is not
  `firstParty`.
- **Exact IDs:** the CLI lists its current versions under names that move
  (`default`, `opus`), each with a `resolvedModel`. attn lists the resolved ID,
  keeps a `[1m]` suffix, which the CLI leaves out when it reports the running
  model, and drops `default` `[2.1.358, measured]`.
- **Defaults:** attn marks the model the `get_settings` answer applies as the default, and gives
  each model that offers it the applied effort as its default effort.

### One-shots and the vision check

`[2.1.353]`

- **One-shots:** `run_headless_task` runs `query::start` with
  `claude_headless_options`: permission mode `dontAsk`, no setting sources,
  strict MCP config, no session persistence and `title: "attn one-shot"`.
  The title keeps the CLI from asking the model a second time for a session
  title ([Headless](../sdk-contract/headless.md)).
- **Vision check:** `rust/attnd/commands/src/vision_check.rs` sends the question and the
  image as one message of a stream prompt through `query::start`, with no
  tools, no setting sources, one turn and `title: "attn vision-check"`. Without
  `--model` it takes the first standard model that the started CLI lists
  ([Vision check](../sdk-contract/headless.md#vision-check)).

### Model call spare

`[2.1.353]`

- **Prewarm (`rust/attn-adapters/src/claude/spare.rs`):** the spare is
  `query::prewarm` with a cold one-shot's options (`claude_headless_options`,
  `tools: []`) and a scratch `attn-one-shot-*` folder as `cwd`, with no
  model or instructions. The CLI spawns with `--await-claim`, answers
  `initialize` in about 85 ms and waits on stdin. Parked, it holds about
  122–126 MB RSS and uses 0.33 CPU s in 10 minutes, with no SIGSTOP. A spare
  parked 10 minutes still answers a claim. When the daemon dies, stdin closes
  and the CLI exits within 12 ms.
- **One claim per call:** the call claims it with the same folder, its model
  and its instructions as `appendSystemPrompt`, then sends the input. The CLI
  exits after the result, and closing the spare removes the folder. If `claimed`
  rejects, the spare is `SpareUnusable` and the call runs cold. A claim
  carries no effort, schema, bound or folder, so a call that names one runs
  cold.
- **Same request as cold but the identity:** messages, model, tools and every
  other field but `metadata` match a cold `query::start` byte for byte. Only
  the CLI's identity block differs. A claimed spare's is "You are Claude Code,
  Anthropic's official CLI for Claude, running within the Claude Agent SDK."
  (94 chars), and a cold one-shot's is "You are a Claude agent, built on
  Anthropic's Claude Agent SDK." (62 chars). The reference SDK sends the same,
  so no option changes it (`headless/spare-prewarm-claim` against
  `headless/spare-cold-query`).
- **Speed:** against the fake API, claim to answer takes 63 ms median (p90
  67): 41 ms to the result and 23 ms for the CLI to exit. A cold
  `query.Start` takes 135 ms. In production a cold call's overhead (took
  minus model time) is 1.17 s median against 0.13 s on the spare. The
  difference is mostly start-up network and sign-in work, which the fake API
  cannot show. The spare should do that work before the claim; this is not
  measured on the real API.
