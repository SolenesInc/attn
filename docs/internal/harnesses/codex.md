# Codex

Codex runs in a terminal session and, behind `chat_agents_enabled`, in a
chat. Rules for adding claims: [Harness behavior](../harnesses.md).

## Terminal

attn runs every Codex terminal as a `--remote` TUI on a shared app-server.

### Lifecycle, hooks and TUI

- **SessionStart:** sources are `startup`, `resume`, `clear`, `compact`, `fork`
  `[60947e2341]`. A new chat fires SessionStart lazily at the first turn,
  before UserPromptSubmit. `/new` reports `startup`; `/clear` reports `clear`.
- **Subagents & `/agents`:** `/agents` switches the terminal among root
  sessions (including sessions from other terminals); `/multi-agents` switches
  subagents. Subagents fire `SubagentStart`, never `SessionStart`/`SessionEnd`
  `[60947e2341]`.
- **Hook execution & types:** only `command` and `mcp_tool` hooks run (`prompt`
  and `agent` are skipped) `[0.164]`. `--remote` hooks run in the app-server
  and cannot name the terminal. When
  Stop fires, all `token_count` events are already in the rollout (only
  `task_complete` follows) `[0.164.0]`.
- **Idle startup signal:** launched with no prompt in a trusted folder, the TUI
  sets its title and emits OSC 7501 `state=idle` once chat starts (~2.7 s)
  `[0.164.0]`.
- **Single-writer lock screen:** a Codex the user runs outside attn, with
  `codex resume <id>` or `/resume <id>` on a conversation another process
  holds, shows a lock screen (`r` retry, `f` fork, Esc/`^C`/`q` exit)
  without firing hooks or writing. `f` forks with
  `session_meta.forked_from_id`. Esc exits 0 `[0.162.1]`.

### Skills

`[0.174.0 in codex exec, and the 0.174.0 TUI over a 0.171.0 background
service; measured with project skills in .agents/skills on gpt-6.2-sol]`

- **Hiding a skill from the model:** `agents/openai.yaml` in the skill's
  folder holding

  ```yaml
  policy:
    allow_implicit_invocation: false
  ```

  keeps the skill out of the skills list in the developer message. Codex
  ignores `disable-model-invocation` in `SKILL.md`: a skill with only that
  key loads without a warning and is listed to the model. Asked for what its
  description covers, the model opened it unprompted in both of two runs, and
  followed it in one.
- **Typing a skill:** skills autocomplete after `$` as `[Skill]` rows, not
  after `/`, and a hidden skill is listed too. `$<name>` runs it in the TUI
  and in `codex exec`: Codex adds a user message holding
  `<skill><name>…</name><path>…/SKILL.md</path>` and the file's text, with
  an absolute path. A plain request that names a hidden skill also runs it: the
  model searched the skill directories for it.
- **Relative links:** the model resolves `../<other-skill>/…` from the
  injected path. A typed hidden skill read `../<other-skill>/references/<x>.md`,
  and a typed skill read a file inside a hidden skill's folder. A typed skill
  whose link pointed at a hidden skill's `SKILL.md` was not followed: the
  model read `disable-model-invocation: true` in that file and told the user
  to type `$<name>`.

### `/side` ephemeral conversations

`[0.167.0]`

- `/side` forks an ephemeral conversation: own `session_id`, no
  rollout, `transcript_path: null` in every hook. `CODEX_THREAD_ID` is set in
  shell tools, unset in hooks.
- Fires SessionStart `fork`, UserPromptSubmit, PreToolUse/PostToolUse, Stop.
  `ctrl-/` switches without hooks; `ctrl-c` discards without SessionEnd/Stop.
  Parent and side can run turns concurrently; TUI status follows whichever is on
  screen.
- `shell_environment_policy.set.<NAME>` in the ephemeral `thread/fork` `config`
  reaches shell tools (merged with server env), not hooks.

### Rollouts and local memories

- **Rollout format `[0.167.0]`:** no rollout is written until the first prompt
  (filename has launch time, `session_meta` has first-prompt time).
  `session_meta.history_mode` is `paginated` (default in 0.167.0) or `legacy`
  (never mixed in one file):
  - `paginated`: writes `event_msg` `item_completed` (`item.type: "UserMessage"`,
    etc.), never `user_message`/`agent_message`/`agent_reasoning`.
  - `legacy`: writes `user_message`, `agent_message`, `agent_reasoning`.
  - In both modes, `response_item` `role: "user"` also holds `AGENTS.md` and
    environment context, not just user prompts.
- **Disabling local memories `[4aa94dce]`:** set both `features.memories=false`
  (disables instructions + startup pipeline) and
  `memories.generate_memories=false` (prevents later sessions from extracting
  from this conversation). `memories.use_memories=false` alone leaves the
  pipeline running.

### MCP over HTTP

`[0.167.0–0.171.0]`

- Sends `initialize` (`2025-06-18`), `notifications/initialized`, `tools/list`,
  no GET. A turn's tool list waits for starting servers up to
  `startup_timeout_sec` (default 30 s) unless a cached catalog exists `[0.164]`.
- **Tool approval `[0.167.0, read from the source and measured]`:**
  `mcp_servers.<name>.tools.<tool>.approval_mode` (`auto`, `prompt`, `writes`,
  `approve`) wins over the server's `default_tools_approval_mode`, which wins
  over `auto`. A `thread/start` or `thread/fork` `config` honours the dotted
  per-tool key. `approve` skips the user and the auto-review reviewer
  in every approval policy and sandbox, for direct and subagent calls. `auto`
  asks unless the tool has `readOnlyHint` (or `destructiveHint` and
  `openWorldHint` both false). Asking means the user under `on-request` (Allow,
  Allow for this session, Always allow, Cancel),
  the reviewer under `approvals_reviewer = "auto_review"` (its reviews are in a
  `guardian` subagent rollout of the conversation), a failed call under `never` with a sandbox ("MCP tool
  call requires approval, but approval policy is never"), and no ask under
  `never` with full disk write (read from the source only). `prompt` asks on
  every call and offers no remembering. MCP calls leave from the Codex process,
  outside the sandbox.
- **Tool results `[0.167.0, 0.171.0, read from the source]`:** a direct call
  gives the model `structuredContent` as JSON when there is one, else the content.
  A code-mode script gets the result without `_meta`, both `content` and
  `structuredContent`, and the model reads what the script prints:
  `text(r.content)` prints `[]` when the server sends no content, and `text(r)`
  prints both fields, so it shows a result twice.
- **Large tool results `[0.164.0, read from the source]`:** a direct call's
  text is cut to the model's `truncation_policy`, 10,000 tokens with a 1.2
  allowance (about 48,000 bytes) for every bundled gpt-5.5, gpt-5.6 and gpt-6
  model, keeping its head and tail around `…N tokens truncated…`; nothing is
  saved. A code-mode script gets the whole result, and what it prints is cut at
  10,000 tokens (about 40,000 bytes) under a `Warning: truncated output`
  header, unless the script's first line is
  `// @exec: {"max_output_tokens": N}`. A server cannot raise either; a user's
  config can set a tool's `output_token_limit`.
- **Images in tool results `[0.167.0, read from the source]`:** a direct
  call's `image` block reaches the model as an input image (high detail, scaled
  to fit 2,048 a side), when the model takes image input; otherwise the model
  reads "image content omitted because you do not support image input". With
  `structuredContent` the image is dropped. Output truncation cuts text only.
  A code-mode script gets each image's base64 in `r.content` and shows a
  picture only by calling `image(r.content[i])`; printing `r` or `r.content`
  puts the base64 in the model's context as text. Because Codex defers attn's
  tools and its agents call them from scripts, Codex leaves `ToolImages` off.
- **Deferred tools `[0.167.0, measured on gpt-6.2-sol]`:** an MCP server's
  tools are deferred. The rollout names the server in `world_state`
  `state.tools`, not in `additional_tools`, and the model's first script
  usually lists `ALL_TOOLS` to read their descriptions, one request per session.
- **No MCP push `[0.174.0]`:** Codex declares no
  `io.modelcontextprotocol/events`, calls no `events/*`, and drops an
  unsolicited event, `resources/updated`, `tools/list_changed` and logging
  notification without refetching. Whether any reaches the model was not
  probed. Probe: seed `s-7qqgjf`, `r2-mcp-events-measurements.md`.

### Updates and versions

`[0.162.1–0.163.0]`

- `codex --version` prints `codex-cli <version>` in 10–30 ms.
- Only TUIs write `<CODEX_HOME>/version.json` (non-atomic, refreshed in
  background if missing or >20 h old). `-c check_for_update_on_startup=false`
  disables the update prompt, banner and `version.json` refresh.
- `codex doctor --json` takes 10–14 s (2–3.5 s CPU) and exits 1 if any check
  fails while still printing full JSON to stdout (`codexVersion`,
  `checks["updates.status"].details["latest version"]`; skips npm `latest`
  check on npm installs).
- `codex update` supports only npm (`CODEX_MANAGED_BY_*`), standalone
  (`<CODEX_HOME>/packages/standalone/releases/`), and macOS Homebrew
  (`/opt/homebrew`, `/usr/local`); Linuxbrew and `app-server-daemon` binaries
  exit 1. It refuses `--remote`. Only standalone keeps old version directories;
  npm and brew cask delete the old binary after install.

### Headless runs (`codex exec`)

`[0.167.0–0.171.0]`

- `codex exec -` reads stdin up to 1,048,576 chars (1 char more fails before
  any request with `input_too_large`).
- `-c model_instructions_file="<path>"` replaces base instructions without
  putting text in `ps` or hitting Linux's 128 KiB argv limit (tested to 1 MiB).
- **Tool/context stripping:** set `features.view_image=false`,
  `features.sleep_tool=false`,
  `tools.experimental_request_user_input.enabled=false`, `agents.enabled=false`,
  `skills.include_instructions=false`, `include_permissions_instructions=false`,
  `include_apps_instructions=false`, `include_collaboration_mode_instructions=false`,
  `include_environment_context=false`.
- **Unremovable tools & quirks:** models with `tool_mode: code_mode_only` still
  declare sandboxed `exec` and `wait` (in `additional_tools`, not top-level
  `tools`). Models listing `send_message_to_user_async` print its output as an
  `agent_message` line on stdout. A catalog entry declaring zero tools causes
  `0.171.0` to send `model.base_instructions` twice.
- **`CODEX_HOME/AGENTS.md`:** always sent as a user message in every root
  conversation, even under `--ignore-user-config`; no setting disables it
  `[0.171.0]`.

### Socket, startup and hooks

- **Socket path:** `codex app-server --listen unix://PATH` serves WebSocket
  (`GET /rpc`); `PATH` is a symlink into `/tmp/codex-daemon-<uid>/` named by
  SHA-256 of canonicalized `PATH` `[0.158.0–0.167.0-alpha.4]`. Resolve the
  symlink before dialing long paths. On Linux, `systemd-tmpfiles` can delete
  the aged symlink while the listening socket stays reachable `[0.164.0]`.
- **Hooks:** server `-c` hooks are session-flag hooks trusted via
  `hooks.state."/<session-flags>/config.toml:<event>:0:0".trusted_hash`. They
  run in the server's env with `cwd` = conversation cwd and stdin carrying
  `session_id`, `transcript_path`, `cwd` `[0.160.0]`. Shell tools inherit
  `CODEX_THREAD_ID` and server `-c shell_environment_policy.set.*` across all
  conversations `[0.160.0]`.
- **Open-file limit:** Codex never raises `RLIMIT_NOFILE`; processes launched
  from a macOS app inherit 256 and fail under concurrent `command/exec` with
  `os error 24` (`openai/codex#44682`) `[0.162.1]`.
- **Sandbox + attn socket:** under `workspace-write`, `on-request` and code
  mode, `exec_command` fails to dial attn's Unix socket (`operation not
  permitted`) unless allowed via `prefix_rule` in
  `<CODEX_HOME>/rules/default.rules` `[0.165.0]`.
- **Server version:** `initialize` returns `userAgent` as
  `<originator>/<version> (...)`, where `originator` is fixed to the first
  client's `clientInfo.name` `[0.162.1]`.
- **Request order:** the app-server queues requests by what they are about,
  across all connections. Most requests that name a conversation run one at a
  time; `thread/start`, `thread/turns/list` and `thread/loaded/list` wait in no
  queue `[0.167.0]`. `config/read` queues with config and plugin requests, not
  with conversations: it answers while a `thread/inject_items` hangs and waits
  while a `marketplace/add` clones `[0.179.0]`. The TUI reads the config itself
  at startup and before `/new`, so it waits there before attn sends its own
  `config/read` `[0.167.0]`.

### Conversations, resume, permissions and subagents

- **Disk persistence trap:** `thread/start` writes nothing to disk until
  `thread/inject_items` (developer message) writes it; `thread/resume` fails
  with `no rollout found` if never written, breaking TUI reconnects `[0.160.0]`.
  With a read-only `sessions/`, `thread/inject_items` fails (`Permission
  denied`) while `turn/start` still runs without saving a rollout, so attn must
  refuse a new conversation whose inject fails `[0.166.0]`.
- **Single writer:** while an app-server holds a conversation loaded, another
  app-server or a `codex resume` outside it gets `already has an active writer` until
  it unloads (~60 s after going idle with no subscribers) `[0.160.0]`.
- **`thread/resume` settings traps:**
  - Applies `developerInstructions` only when loading, and the model first
    reads them after the next compaction, which rebuilds the history from the
    instructions the conversation is loaded with `[0.179.0]`.
  - Applies `approvalPolicy`, `approvalsReviewer`, `sandbox`, and `config`
    **only** when loading an unloaded or unsubscribed idle conversation;
    ignored if any connection is subscribed or a turn is running `[0.162.1]`.
  - Without those fields, restores approval policy and reviewer, but restores
    sandbox only from a permission profile (otherwise falls back to the
    server's configured sandbox, e.g. `read-only`) `[0.162.1]`.
  - Rewrites any non-running in-progress turn as interrupted `[1ffa95e]`.
- **`developerInstructions` replaces the user's `developer_instructions`** on
  `thread/start`, `thread/fork` and `thread/resume`. The TUI sends none on
  start and resume, the user's own on `thread/fork`, and its side text after
  them for `/side` `[0.179.0]`. When the TUI sends none, attn reads the user's
  text with `config/read` and sends it before its own.
- **History the model reads:** the `replacement_history` of the rollout's last
  `compacted` record, plus the `response_item` records after it. A fork's
  rollout starts with `session_meta.history_base` (`thread_id`,
  `end_byte_offset`) and holds none of the parent's records. A fork keeps the
  parent's history, so it shows no new `developerInstructions` before its first
  compaction. `thread/read` gives an ephemeral conversation no `path`
  `[0.179.0]`.
- **`thread/inject_items`:** the item survives reopening and
  `thread/revert`, and a compaction drops it. During a turn it costs one more
  model request when the turn ends `[0.179.0]`. attn uses it to add its intent
  map to a conversation whose history holds none of the map's rows, just before
  a `turn/start`, or before `/side` forks an idle conversation
  (`rust/attn-adapters/src/codex/thread_map.rs`). After an automatic
  compaction inside a turn, a conversation still loaded with instructions from
  before the map lacks it until the next prompt.
- **`--remote` TUI permission traps `[0.160.0–0.163.0]`:**
  - Refuses `--add-dir` (use experimental `runtimeWorkspaceRoots` on
    `thread/start`, which replaces `[cwd]`; `/tmp` stays writable).
  - Refuses to resume with `"Permission overrides are not supported when
    resuming a remote task."` if launched with
    `--dangerously-bypass-approvals-and-sandbox`, `-c` approval/sandbox flags,
    or after `/permissions`.
- **Archive & rename:** `thread/archive` shuts down a loaded conversation
  (aborting running turns/compacts) and moves the rollout to flat
  `archived_sessions/`; `thread/unarchive` restores it `[0.164.0]`.
  `thread/name/set` appends to `$CODEX_HOME/session_index.jsonl` (visible to
  all servers on that `CODEX_HOME`) `[0.162.1]`.
- **Subagents & `/agents`:**
  - Server-side `spawn_agent` emits `thread/status/changed` (no
    `thread/started`) plus child turn/item/hook notifications; `thread/read`
    returns `parentThreadId` and survives daemon restarts (`thread/loaded/list`
    still lists the child without `thread/started` replay) `[0.165.0]`.
  - `/agents` resumes the picked root conversation, except an unprompted
    conversation the TUI itself started, where the TUI stays subscribed and
    switches silently until the first `turn/start` `[0.162.1]`.
  - `/new` and `/clear` call `thread/start` before the first prompt, queuing
    SessionStart until the first turn `[0.162.1]`.

### Turns, steering, interrupt and status

- **Turn control `[0.167.0]`:**
  - `turn/steer` requires `expectedTurnId`; refuses compact turns with
    `activeTurnNotSteerable` (`thread/compact/start` runs as a turn; TUI queues
    user prompts until it ends).
  - `turn/interrupt {threadId, turnId}` replies `{}` before the turn finishes;
    `thread/status/changed` `idle` and `turn/completed` `interrupted` follow
    within milliseconds. Interrupted commands stay alive as background
    terminals.
  - `turn/start` while active returns the running turn's id without starting a
    new turn; call after `idle`.
- **Notifications & approvals:** every connection gets `thread/status/changed`
  (`idle`, `notLoaded`, `active` with `waitingOnApproval` /
  `waitingOnUserInput`), `thread/name/updated`, `thread/closed`. Only
  subscribers get turns, items, and approvals (resuming replays pending
  approvals with the same id; any subscriber settles them) `[0.160.0]`.
- **Stop hook ordering:** Stop runs inside the turn before `idle`, so `idle`
  without Stop means interrupted or cut off `[1ffa95e]`.
- **OSC 7501 & guardian:** TUI emits `app=codex` `idle|working|blocked`
  (`kind=permission|question` in builds after `#54114`), ignoring
  `thread/status/changed`. Under the guardian reviewer, `PermissionRequest`
  fires before review with no answer hook, and the TUI stays `working`
  (guardian-approved background terminals may emit no `PostToolUse`)
  `[0.163.0–0.164.0]`.
- **Background terminals:** conversation is `idle` while post-turn background
  terminals run (`thread/backgroundTerminals/list`), while the TUI reports
  `working` until they exit `[0.164.0]`.
- **Stuck MCP startup round `[0.164.0–0.167.0]`:** TUI reports `working` until
  every MCP server from its launch config leaves `starting`
  (`mcpServer/startupStatus/updated`, not replayed, 30 s default
  `startup_timeout_sec`). Joining a conversation mid-round or removing an MCP
  server from `config.toml` after TUI launch can leave the TUI permanently
  reporting `working` across later turns while prompts still run.

### Folder trust

`[0.164.0–0.167.0]`

- The app-server resolves trust from the exact folder or its git repo root
  (main repo for worktrees), never other ancestors.
- The `--remote` TUI asks the server via `config/read`, so `-c
  projects."<folder>".trust_level` on the TUI does not bypass the prompt. It
  prompts inside and outside projects `[0.167.0]`.
- On a non-default daemon socket, `--remote` checks only the exact folder
  (prompting in every new worktree unless a `.codex/` directory exists under
  the trusted repo root). Explicitly untrusted folders cause `--remote` to exit
  at launch.
- While `"Trust this folder?"` (`"1. Trust and continue"`) is open, the TUI
  sets no terminal title (OSC 0/2) and sends no OSC 7501 `[0.167.0]`; losing
  the server leaves the TUI unable to reconnect (`remote app-server worker
  channel is closed` on accept).

### Drain, shutdown and TUI reconnect

`[0.162.1–0.167.0]`

- **Drain:** first SIGTERM/SIGINT (or SIGHUP, which can never force exit)
  starts an unbounded drain—rejecting `turn/start`, `turn/steer`,
  `thread/{start,resume,fork,archive}` with `-32600` (`data.reason:
  "serverShuttingDown"` in `0.163.0+`), while reads, `turn/interrupt` and
  approvals still work. Pending approvals, questions, and title generation keep
  the drain open. Second SIGTERM/SIGINT forces exit.
- **Shutdown:** closes socket and drops clients with raw EOF (no WS close
  frame), then shuts down conversations (up to 10 s each; slow when MCP servers
  are running, 9–16.5 s observed) while ignoring signals.
- **Process-group / npm / PTY host traps:**
  - npm's `bin/codex.js` forwards SIGTERM to the native binary, so one SIGTERM
    to the process group hits the server twice and forces exit; a second
    SIGTERM to node alone is not forwarded.
  - If a PTY host dies, SIGHUP leaves an active app-server draining forever
    reparented to launchd—attn must kill the terminal's process group when its
    host/worker dies.
- **TUI reconnect `[0.163.0]`:** retries at 0, 1, 2, 4 s then every 8 s up to
  120 s (keeping typed drafts; reporting `working` during reconnect), then
  stays permanently offline. Pending approvals do not survive server restart.
  Against a draining server, `turn/steer` exits 1, `turn/start` drops the
  prompt, and a new `--remote` TUI exits 1. A TUI waiting on `thread/start`
  tolerates a 60 s server hold `[0.166.0]`.

### attn tools over MCP and ephemeral model calls

`[0.171.0]`

- **Per-conversation MCP config:** pass `mcp_servers.<name>.{url,
  http_headers.Authorization, tools.<tool>.approval_mode}` (the per-tool key
  measured on 0.167.0) on `thread/start` (inherited by subagents; pass on
  `thread/fork` for `/side`), optionally with `omit_tools_from=["deferred"]`. Kept for the conversation's
  loaded lifetime (later subscribed `thread/resume` ignores `config`). A name that
  the user's `config.toml` or a trusted project's `.codex/config.toml` already
  holds is merged into that entry, so a plugin server of the same name inherits
  the user's `bearer_token_env_var` `[0.167.0]`. `config/read` with `cwd` lists
  exactly the servers that merge; an untrusted project is neither listed nor
  merged `[0.167.0]`. A
  `codex resume <id> --remote … -C <folder>` sends that folder as `cwd` on
  `thread/resume`, also for a conversation recorded in another folder
  `[0.167.0]`, so the folder attn asks `config/read` about is the one Codex loads.
  The `/resume` picker and `/side` forks are not measured.
- **`tools/call` caller identity:** `_meta.threadId` is the calling
  conversation (subagent's own id, or ephemeral `/side` id), matching
  `CODEX_THREAD_ID`; `_meta.sessionId` is the root conversation. Server `name`
  hyphens become underscores in code-mode tool names. Deferred namespace
  listings truncate `initialize` `instructions` to the first line (max 250
  chars). In code mode, `outputSchema` TypeScript generation expands at most 32
  `$ref`s per schema (property-name order) and emits `unknown` for later ones
  `[0.167.0]`. MCP calls run in the app-server, outside the sandbox.
- **Ephemeral model calls (`rust/attn-adapters/src/codex/oneshot.rs`):** run
  as an ephemeral `thread/start` on the shared app-server with
  `features.hooks=false`, `mcp_servers.<name>.enabled=false` for user MCP
  servers, and the `codex exec` tool-stripping flags. Keeps user `config.toml`
  settings (unlike `codex exec --ignore-user-config`), never writes to disk,
  and unloads after closing the connection. First turn still pays ~0.5 s for an
  unskippable git-attribution HTTP fetch (~2.95 s median vs ~4.48 s via
  `codex exec`).

## Chat

The chat adapter runs `codex-acp` (npm `@agentclientprotocol/codex-acp`),
which speaks ACP over stdio and starts a Codex app server of its own.
Versions in this part are the package's. The journals behind each claim are
on spike seed `s-0f85xz`, and
`internal/fakeagent/codex-acp.journal` holds the lines the fake plays.

### Handshake and sessions

- **Capabilities:** `initialize` answers `loadSession: true`, the session
  methods `resume`, `list`, `close`, `delete` and `fork`, and
  `sessionCapabilities` `options`, `title`, `additionalDirectories` and
  `systemPrompt`, MCP over `http` and `acp` but not `sse`,
  `_meta.steering.supported`, and the auth methods `api-key` and `chat-gpt`
  `[2.13.0]`. attn sends its launch instructions with `systemPrompt` mode
  `append` on `session/new` and `session/resume`. Codex adds them after the
  user's `developer_instructions`. Once a session has had a turn, the model
  reads the instructions of a `session/resume` only after the next compaction,
  which puts one copy of them in the history (`ReloadsAtCompaction`)
  `[2.13.0, codex 0.172.0]`. So attn also puts changed instructions in front
  of the next prompt, once per change. A compaction keeps that copy too, as it
  keeps the user's messages, before the resumed instructions
  `[2.13.0, codex 0.172.0]`.
- **Slash commands:** codex-acp runs a prompt as a command only when its first
  text block starts with `/` (`parseCommand` in `src/CodexCommands.ts`)
  `[2.13.0]`, so changed instructions wait for the next prompt that is no
  command. `available_commands_update` names each skill `$<name>`, which
  Codex's own commands never start with (`buildAvailableCommands`)
  `[2.13.0]`.
- **attn's MCP server goes in `CODEX_CONFIG`:** codex-acp keeps only the URL and
  headers of a server that `session/new` names, so an approval sent there is
  lost (`prepareMcpServer`). attn puts its server in `CODEX_CONFIG` with
  `approval_mode="approve"` for `attn_record`, `skill`, `ask`, `tell`, `say`,
  `ask_answer`, `ask_pass` and `bot_msg`, beside the background compaction settings, and leaves it out of `session/new`
  (`AttnServerInEnv`). Those then run with no card in Accept edits and no
  Guardian review in Auto. `attn_do` gets the card or the review. Plugins' servers
  still go in `session/new`: codex-acp runs both sets, and the plugin's tools
  keep asking. Live turns called all of them but `tell`,
  `say`, `ask_answer`, `ask_pass` and `bot_msg` `[2.13.0]`.
- **The credential stays out of `CODEX_CONFIG`:** codex-acp logs its config when
  it starts, so the config names the variable (`bearer_token_env_var`) and the
  agent's environment holds the value. Codex writes its whole environment, that
  value included, to `$CODEX_HOME/shell_snapshots/*.sh` with mode 0644
  `[codex 0.172.0]`. The credential works only for its own chat, and until the
  chat closes.
- **Compaction:** codex-acp sends `compaction_update` (`in_progress`,
  `completed`, `failed` or `cancelled`, with `error`) only to a client
  that declares `clientCapabilities.session.compaction`
  (`src/CodexSessionCompactions.ts`) `[2.13.0]`. attn declares it, and
  reads the first `usage_update` after `completed` as the size after.
- **Before its session:** `session/new` sends `_auth/status_update` and
  `auth/status_update` before its answer, and its answer carries `models` and
  `configOptions` (`model`, `reasoning_effort`, `fast-mode`, `mode`,
  `collaboration_mode`) `[2.13.0]`. attn reads `model`, of category `model`,
  and `reasoning_effort`, of category `thought_level`, with `low`, `medium`,
  `high`, `xhigh`, `max` and `ultra`.
- **Efforts per model:** `reasoning_effort` offers the current model's
  efforts alone: `gpt-6-luna` and `gpt-5.6-luna` lack `ultra` `[2.13.0]`.
  `models.availableModels` also lists an id per model and effort, such as
  `gpt-6-luna[max]`, in ACP's older model selector, which attn does not
  read. attn's probe sets its session to each model in turn and reads
  `reasoning_effort` from each answer (`EffortsBySwitching`), which leaves
  `~/.codex/config.toml` unchanged. After
  a switch, codex-acp keeps the session's effort `[2.13.0]`.
- **Resume:** attn sends `session/resume`, because Codex states it.
  `session/load` replays the user's messages, and after its answer sends an `agent_message_chunk` that warns the session was
  recorded on another model, then a `session_info_update` with
  `_meta.codex.threadStatus` `idle` `[2.13.0]`. attn takes Codex to start
  no work of its own, so it opens no run for what Codex sends with no prompt
  open and drops such a warning. Whether Codex runs a turn by itself, as
  Claude Code does after a background command, and whether resume sends the
  warning, are not measured.
- **Going back:** to a client that declares `session.cursors` and
  `session.rewind`, codex-acp sends a `cursor_update` with a `rewind` capability
  as each prompt starts: the place before that prompt. A command such as
  `/status` gets none, nor does the first prompt of a session or the first after
  a `session/resume`, so attn opens a chat that went back with `session/load`.
  The load sends the earlier cursors again, and attn ignores those.
  `session/rewind` then cuts the session for good and keeps its id, so a Codex
  chat has no Bring back. A cut at a cursor that is gone answers -32602, which
  is how attn knows, after a daemon restart, that the cut was made. The next
  turn read all the turns that stayed from the cache, and a cut before a
  `/compact` worked. 2.18.0 offers `session/rewind` only in ACP v2, so attn pins
  2.17.0 `[2.17.0, codex 0.179.0]`.
- **A summary of the turns that leave:** ACP has no question beside a session, and
  a copy of the session would read nothing from the cache, so attn asks with a
  `session/prompt` that the chat does not show. One read 98.6%
  of its input from the cache. codex-acp states tokens and no cost, so attn
  counts the question's tokens itself. Given a rule to run a command
  before each handover note, Codex ran none in any mode
  `[2.13.0]`. Going back with a summary was run on `[2.17.0, codex 0.179.0]`.
- **Tools that arrive late:** the first prompt after Codex finds more MCP tools
  or skills carries them, about 6,200 tokens in one chat. When that prompt is
  among the turns that left, the next one carries them again
  `[2.17.0, codex 0.179.0]`.

### One conversation, one app server

- **Shared Codex home:** `codex-acp` starts its own Codex app server over the
  same `CODEX_HOME` as terminal Codex, so a chat's thread is a conversation
  terminal Codex can resume, and a thread loaded in two app servers is written
  by both `[2.13.0]` (plot `s-02kyhc` F15). A `/resume` typed in a running
  terminal Codex loads the thread in that Codex's app server before attn hears
  of it.

### Turns and sign-in

- **Steering:** `_session/steering` with `idleBehavior` `promptRequired` adds
  a prompt to the turn that runs and answers `injected`, or answers
  `promptRequired` when no turn runs. A `session/cancel` after a steer ends
  the turn `cancelled`, runs nothing more, and the next prompt works, with
  the steer's words still in the conversation (2 of 2). `reject_once` ends
  the turn `cancelled` too, so the words of a refusal go as the next prompt
  (3 of 3) `[2.13.0]`. Steered while an approval waited, 8 of 9
  turns went on after the answer; one hung until the probe's 150 s tripwire,
  with no cause found, and did not recur in 8 further runs. 8 of 8 turns
  without a steer went on.

- **Signed out:** a prompt gets `session_info_update` with
  `_meta.codex.threadStatus` `active`, then `systemError`, then error -32000
  `Authentication required` `[2.13.0]`. The chat shows a failed run with
  that message. An `auth.json` written from a test account's access token
  signs `codex-acp` in, and every turn then fails with 401
  `rejected_by_access_enforcement` `[2.13.0]`.
- **No login of its own:** `initialize` lists `api-key` and `chat-gpt`,
  neither of type `terminal`, even when the client states `auth.terminal`;
  with no Codex sign-in, `session/new` answers -32000 `Authentication
  required` `[2.13.0]` (with an empty `HOME`). attn
  signs a Codex chat in with Codex's own `codex login --device-auth` in a
  terminal, found as Codex's terminal adapter finds its program, because the
  sign-in lands in the `CODEX_HOME` both share. It signs out the same way,
  with `codex logout` `[codex 0.172.0]`.
- **The plan's limits:** `initialize` answers `agentCapabilities.quota`, and
  `quota/status` needs no session `[2.17.0]`. It answers `pools`, whose
  `codex` pool has the meters `primary` and `secondary`, each with
  `usedPercent`, `window` (`PT5H`, `P7D`) and `resetsAt`. The notification
  `quota/status_update` sends the pools again once they changed: all of them
  after a `quota/status`, and before one only those that Codex has named since
  (`src/AccountQuota.ts`). With an API key there are none. Only the capability
  was seen in a run, and the rest is read from the code. attn asks as a chat
  opens, at most every five minutes over all chats, and shows a meter only when
  its window is 5 hours, 7 days or 30 days.
- **Download:** codex-acp ships on npm only, with no archive in the ACP
  registry, and runs the `codex` it finds through `CODEX_PATH` or `PATH`;
  its package depends on `@openai/codex` `^0.179.0` `[2.17.0]`. attn installs
  both into its own folder with npm and puts their `.bin` first on PATH.
- **Modes:** `workspace-write` runs commands in a sandbox and asks only to
  leave the workspace or use the network (`on-request`), so in Accept edits a
  sandboxed command gets no card. `read-only`, the one stricter preset, asks
  before edits too. `agent` has Codex's reviewer answer `[2.13.0]` (read from
  the source).
- **Not measured:** a second `session/prompt` during a turn, usage and cost,
  permission options, what each mode asks about, and kills in a turn.
  `test-accounts` holds no Codex sign-in (plot `s-02kyhc` F28).
- **Idle cost:** two processes, 259 MB, and 590 ms of CPU in 20 idle seconds
  while signed out `[2.13.0]`. No journal shows how Codex marks a command it
  leaves running, so attn cannot tell an idle agent from one whose command
  still runs, and keeps the agent while the chat is open.
