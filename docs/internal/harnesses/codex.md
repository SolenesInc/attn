# Codex harness behavior

Codex hooks, skills, `/side`, rollouts, memories, updates and `codex exec`.
attn runs every Codex session as a `--remote` TUI on a shared app-server; for
those, see [Codex app-server](codex-app-server.md).
Rules for adding claims: [Harness behavior](../harnesses.md).

## Lifecycle, hooks and TUI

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

## Skills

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

## `/side` ephemeral conversations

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

## Rollouts and local memories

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

## MCP over HTTP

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

## Updates and versions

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

## Headless runs (`codex exec`)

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
