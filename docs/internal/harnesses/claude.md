# Claude Code

Claude Code runs in a terminal session and, behind `chat_agents_enabled`, in
a chat. Rules for adding claims: [Harness behavior](../harnesses.md).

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
  regardless of `$SHELL` `[2.1.319]`. `--settings <JSON>` accepts inline hooks
  `[2.1.296]`.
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
- **Sticky launch instructions:** `--append-system-prompt` stays active after
  `/clear` `[2.1.314]`. Subagents do not receive it (they use their agent
  definition); forks inherit their parent's system prompt including the
  appended text `[2.1.332]`.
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
  but dim with cursor on the first cell in cell styles (same as the empty
  `Try "…"` placeholder) `[2.1.319]`. Enter alone leaves a suggestion unsent;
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
  `internal/harness/internal/claude/trust.go`.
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
  `done`; fresh/interrupted → `idle`; failure → `error`.
- Interactive menus (`/model`, `/resume`, `/config`, `/permissions`, Esc-Esc
  rewind) emit neither OSC 7501 nor hooks `[2.1.303]`.

### Idle auto-compaction

`[2.1.318–319]`

- Fires 54 min after the last main-thread request (6 min before 1h cache
  expiry); Stop and unsent drafts do not reset it.
- Skips silently (no hooks) if auto-compact/`idleCompaction` is off, prefix
  changed, cache is not 1h or expired, timer >60 s late, context <
  `max(100000, CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS ?? 200000)`, newer request
  exists, or rate-limit status is not `allowed` (e.g. `allowed_warning` from
  `anthropic-ratelimit-unified-*-surpassed-threshold` or pacing table).
- Hooks on success: PreCompact `auto`, SessionStart `compact`, PostCompact
  `auto` (~6.5 s, carrying last turn's `prompt_id`), no UserPromptSubmit/Stop.
  On failure: PreCompact only, no screen error. OSC 7501 transitions `working`
  → `done` either way (so `done` without PostCompact = failed compact). Unsent
  composer drafts survive.
- Local verification: `go run ./scripts/fakeclaudeapi check-idle` (~58 min real
  timer; requires `ENABLE_PROMPT_CACHING_1H=1` for API-key sessions, which
  ignore rate-limit headers). Re-run after Claude updates and update this doc,
  the fake API and attn together on failure.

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
  through tool search gets 16,384 (read from the binary). attn's
  descriptions (3,606 at most) and its instructions arrived whole at 3,375
  characters (measured); the generator refuses any over 4,096.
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

### Model call spare

`[2.1.353]`

- **Prewarm (`internal/harness/internal/claude/spare.go`):** the spare is
  `query.Prewarm` with a cold one-shot's options (`claudeHeadlessOptions`,
  `tools: []`) and a scratch `attn-one-shot-*` folder as `cwd`, with no
  model or instructions. The CLI spawns with `--await-claim`, answers
  `initialize` in about 85 ms and waits on stdin. Parked, it holds about
  122–126 MB RSS and uses 0.33 CPU s in 10 minutes, with no SIGSTOP. A spare
  parked 10 minutes still answers a claim. When the daemon dies, stdin closes
  and the CLI exits within 12 ms.
- **One claim per call:** the call claims it with the same folder, its model
  and its instructions as `appendSystemPrompt`, then sends the input. The CLI
  exits after the result, and `Close` removes the folder. If `claimed`
  rejects, the spare is `ErrSpareUnusable` and the call runs cold. A claim
  carries no effort, schema, bound or folder, so a call that names one runs
  cold.
- **Same request as cold but the identity:** messages, model, tools and every
  other field but `metadata` match a cold `query.Start` byte for byte. Only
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
- **Model list:** the `initialize` answer's `models` give `supportsEffort` and
  `supportedEffortLevels` per model, and no default effort, per model or for
  the list `[2.1.337]`.

## Chat

The chat adapter runs `claude-agent-acp` (npm
`@agentclientprotocol/claude-agent-acp`), which speaks ACP over stdio and
runs Claude Code through the Claude Agent SDK. Versions in this part are the
package's.

### Handshake and sessions

- **Capabilities:** `initialize` answers `loadSession: true`, the
  `session/resume` method, `_meta.claudeCode.promptQueueing` and the
  `_session/steering` request `[0.115.1]` (`dist/v1/acp-agent.js`). attn uses
  `session/new`, `session/resume`, `session/load`, `session/prompt` and
  `session/cancel`, and none of the extensions.
- **Resume:** in a new process, `session/resume` replays nothing and the
  next prompt knows the history `[0.115.1]`. Probe on 2026-12-08 (spike
  `s-0f85xz`): from spawn to the answer to `initialize` took 431 ms, and
  `session/resume` answered 614 ms later. `session/load` replays each
  message whole, with the live `messageId` and `toolCallId`, before it
  answers, and took 1.14 s `[0.115.1]`.
- **Survives a daemon restart:** the agent runs in the harness host, so a
  daemon restart leaves it and its conversation running. Probe on 2026-12-08:
  after `attn daemon stop` and `ensure`, a prompt asking for the last word the
  chat replied with got that word `[0.115.1]`.

### attn's tools and instructions

- **Capabilities:** `initialize` states `mcpCapabilities` `http`, `sse` and
  `acp`, and `sessionCapabilities.systemPrompt` with only an `override`
  mode listed `[0.115.1]`.
- **Takes both in each session call:** attn names its `/mcp` as the HTTP
  server `attn` with an `Authorization` header, and appends its launch
  instructions with `systemPrompt` mode `append`. Probe on 2026-12-08: the
  first turn called `attn_record` and the call acted as the chat's session,
  and a later turn answered a question that only the launch instructions
  answer `[0.115.1]`.
- **Keeps neither across processes:** `session/resume` and `session/load`
  build the session's MCP servers and system prompt from that call alone
  (`getOrCreateSession` in `dist/v1/acp-agent.js`), so an agent started again
  for a chat gets both again `[0.115.1]`.

### Work it starts by itself

- **Own turns:** after a background command ends, Claude runs a turn of its
  own. It arrives as updates with no `session/prompt` open, and ends with a
  `usage_update` that carries a `cost` and whose
  `_meta."_claude/origin".kind` is `task-notification`. A prompt's turn ends
  with the same line and kind `human` `[0.115.1]` (measured on 2026-12-08,
  F20 on plot `s-02kyhc`). A turn a scheduler fire starts, such as
  ScheduleWakeup, a dynamic `/loop` or cron, ends with that line with no
  `_meta`, and a `usage_update` amid a turn carries no `cost`
  (`dist/v1/acp-agent.js`, the result's usage) `[0.115.1]`. attn shows that
  work as a run of its own, ends it at the `usage_update` that carries a
  `cost` whatever its origin, and holds input until it ends.
- **After a stop:** until the next prompt, Claude starts no turn of its own
  and drops what the stopped work still makes, but a background subagent's
  calls that the stop left open can still get a `tool_call_update` after the
  cancelled answer (`dist/v1/acp-agent.js`, `startAutonomousCycle` and
  `closeStoppedSubagentToolCalls`) `[0.115.1]`. attn sets those calls, and
  opens no run for anything Claude sends before the next prompt.
- **Stopping it:** `session/cancel` interrupts that work too, and the cycle
  still ends at its result with the same `usage_update`
  (`dist/v1/acp-agent.js`, `cancelTurns` and the result's usage) `[0.115.1]`.
  attn ends the run as interrupted.
- **Background commands:** the `tool_call_update` of a Bash call that went to
  the background carries `_meta.claudeCode.toolResponse.backgroundTaskId`
  (spike journal `claude-bg`) `[0.115.1]`. Only a client that declares the
  AIR `asyncTasks` capability hears when the task ends
  (`dist/async-tasks.js`), and declaring it also changes how the agent
  reports its own turns and stops workflows on cancel `[0.115.1]`. attn
  declares none, so it keeps an agent that left a command running until the
  chat closes or the agent ends.

### Usage, titles and calls

- **Cost:** the `cost` in a `usage_update` is the conversation's cost so far,
  not the turn's, as ACP defines it. It grows across turns and across a resume
  in a new process. In the spike's journals
  (`internal/harness/internal/acp/testdata`), `claude-a` reported 0.00202 USD
  after its first turn and 0.00223 after a second turn of 4 output tokens.
  `claude-resume`, the same conversation resumed in a new process, reported
  0.00254 after its one turn `[0.115.1]`. A cancelled turn and work Claude
  starts by itself also add to it, with no tokens in a prompt answer.
- **Tokens and model:** the answer to `session/prompt` carries the turn's
  tokens, with cache writes not split by how long they last. The
  `usage_update` before it names the model in `_meta."_claude/model"`
  (`claude-haiku-5-5`) `[0.115.1]`.
- **Title:** during the first turn, a `session_info_update` carries a title
  Claude made, such as "Ls and note.txt file" `[0.115.1]`. attn titles a chat
  from its first prompt instead, as it does any session.
- **Calls:** a call opens with `rawInput: {}`, and a later
  `tool_call_update` carries the input and `locations`. Write is
  `kind: "edit"` with `rawInput.file_path`, and Bash is `kind: "execute"`
  with `rawInput.command` and its output in a `console` block `[0.115.1]`.

### Permissions

- **Allow once:** attn answers each `session/request_permission` at once with
  the allow-once option. An allow-always answer writes allow rules for
  WebFetch domains and Skills into the project's `.claude/settings.local.json`
  (`dist/permissions/effects.js`), and leaving plan mode with allow-always
  clears the context or moves the session to auto or bypass mode
  (`dist/permissions/options/tools.js`) `[0.115.1]`. Leaving plan mode always
  offers an allow-once option, "Yes, manually approve edits" `[0.115.1]`.

### Model and sign-in

- **Starting model:** a session starts on `ANTHROPIC_MODEL` if set, else
  `model` in Claude Code's settings, else Claude Code's default `[0.115.1]`
  (`dist/session-model.js`).
- **Models and efforts:** `session/new`, `session/resume` and
  `session/set_config_option` answer with the session's `configOptions`:
  `model`, of category `model`, with `default` ("Default (recommended)"),
  `sonnet`, `fable`, `opus` and `haiku`, and `effort`, of category
  `thought_level`, with `default`, `low`, `medium`, `high`, `xhigh` and
  `max` `[0.115.1]`. Probe on 2026-12-08 on a signed-in test account, with
  no turn: `initialize` took 0.4 s and `session/new` 0.7 s, and
  `session/new` wrote no transcript. attn lists the harness's models from a
  `session/new` in a scratch folder, and sends the model the person picks,
  then the effort, with `session/set_config_option` before the chat's next
  prompt.
- **Stand-ins:** the `default` model's description names the listed model
  it runs by that model's display name without its version ("Sonnet" beside
  "Sonnet 5.5"), or by its resolved id when no listed model runs it
  (`buildModelConfigOption` in `dist/session-model.js`) `[0.115.1]`. The
  `default` effort names none, and leaves the effort to Claude Code
  (`dist/v1/acp-agent.js`) `[0.115.1]`. A session is on both unless
  `model` or `effortLevel` in Claude Code's settings names one. Only a
  JetBrains AIR client (`_meta.jetbrains.air` with `recommendedValue`) gets
  concrete values instead, and that turns on every AIR extension. attn lists
  `default` as an alias of the model its description names, marks that
  model as the default, lists no `default` effort and marks no default
  effort for it, and records a chat on that effort as naming none.
- **Efforts per model:** `effort` offers the current model's efforts alone.
  Sweep on 2026-12-15, switching to each of 16 models: Opus 4.6 and Sonnet
  4.6 lack `xhigh`, and Haiku 4.5 offers no `effort` `[0.115.1]`.
  A client that declares JetBrains' AIR in `initialize`
  (`clientCapabilities._meta.jetbrains.air`, `version` 1, empty
  `capabilities`) gets each model's efforts in `session/new`: each model
  option carries `_meta.jetbrains.air.reasoningEfforts.values`, from Claude
  Code's `supportedEffortLevels` (`modelReasoningEffortsMeta` in
  `src/air-extension.ts`), the stand-in `default` carries those of the
  model it runs only when it finds that model among its own
  (`defaultTarget` in `buildModelConfigOption`) and none otherwise, a model
  with no efforts carries none, and the `initialize`
  answer confirms AIR under `_meta.jetbrains.air` `[0.115.1]`. All 16
  agreed with the sweep, which took 10.9 s. attn's probe declares AIR and
  reads them (`EffortsInAirMeta`), takes a stand-in that carries none as
  stating nothing, and keeps its `effort` values when it is the starting
  model; chats declare nothing. When the starting
  model's stated efforts differ from its `effort` values, the probe keeps
  those values for the starting model alone, lists no efforts for every
  other model, and the daemon log names the harness and the agent's version.
- **Sign-in and transcripts:** it reads `CLAUDE_CONFIG_DIR` and
  `ANTHROPIC_CONFIG_DIR` as Claude Code does. Probe on 2026-12-08: with both
  pointing at a tool home signed in to a test account and
  `ANTHROPIC_MODEL=haiku`, three turns answered, and their transcripts under
  `$CLAUDE_CONFIG_DIR/projects` name `claude-haiku-5-5` `[0.115.1]`. A
  second probe set no `ANTHROPIC_MODEL`: a chat started from the launcher
  on "Default (recommended)", Haiku picked before its first turn, and that
  turn's transcript names `claude-haiku-5-5` `[0.115.1]`.
- **Who is signed in:** around its answer to `session/new` it sends
  `auth/status_update` with `state` `authenticated` and the account as
  `{label: "Claude subscription", active: true}`, or `unauthenticated`
  with no account, and still answers the session `[0.115.1]` (probe on
  2026-12-08, signed in to a test account and signed out). It usually comes
  before the answer, and once in three probes started together on a fresh
  config folder it came 327 ms after it `[0.115.1]` (probe on 2026-12-09), so
  attn's sign-in check reads on past the answer until it comes.
- **Its own login:** `initialize` lists no auth method unless the client
  states `auth.terminal`. With it, it lists two of type `terminal`:
  `claude-ai-login` ("Claude Subscription", args
  `--cli auth login --claudeai`) and `console-login` (args
  `--cli auth login --console`) `[0.115.1]`. attn runs the first as
  `claude-agent-acp` with those args in a terminal on the chat's machine.
- **Its own logout:** `claude-agent-acp --cli auth logout` signs out and
  exits 0, also when no one was signed in `[0.115.1]` (probe on 2026-12-10
  with an empty `HOME`); attn runs it in a terminal as it runs the login.
- **Download:** the ACP registry's claude-acp 0.115.1 archive for
  linux-x64 is 246,186,474 bytes and holds `claude-agent-acp` with the
  Claude Code 2.1.337 it runs, `claude`; its sha256 matches the registry's,
  and run alone from it, `--cli auth status` and `initialize` answer as the
  npm package does `[0.115.1]` (probe on 2026-12-09 with an empty `HOME`).
