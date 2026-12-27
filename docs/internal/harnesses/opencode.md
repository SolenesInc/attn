# OpenCode

OpenCode runs in a chat, behind `chat_agents_enabled`, and in a terminal,
behind `opencode_terminal_enabled`. Rules for adding claims:
[Harness behavior](../harnesses.md).

## Terminal

- `opencode serve --stdio --hostname 127.0.0.1 --port 0` prints one line,
  `{"url": …}`, on stdout and exits when stdin closes, so the PTY host's
  closing of the terminal stops it. It takes its password from
  `OPENCODE_SERVER_PASSWORD` and asks for HTTP basic auth as user `opencode`. `[2.5.1]`
- `OPENCODE_DB` (an absolute path) holds the server's conversations and
  sign-ins. A new database runs the migration
  `20260805200742_import_legacy_credentials` once, which copies
  `$XDG_DATA_HOME/opencode/auth.json` (default `~/.local/share`). OpenCode has
  no variable of its own for its data or state folder. So attn creates each
  profile's database with one server started on an empty data folder, which
  stops once it prints its address, and runs the profile's server on the
  user's own XDG folders. A server's XDG folders reach every command its agent
  runs, which is why they stay the user's own. `[2.5.1]`
- The TUI keeps its prompt history in
  `$XDG_STATE_HOME/opencode/prompt-history.jsonl`. attn gives each profile's
  TUIs their own state folder. The TUI runs no agent commands. `[2.5.1]`
- Limits of that isolation: the GitLab provider reads the user's own
  `auth.json` at run time, and every server shares OpenCode's data folder
  (snapshots, logs) with the user's own OpenCode. `[2.5.1]`
- A version manager's shim reads XDG folders too. Under a moved
  `XDG_DATA_HOME`, mise's shim looked for its installs there and installed
  OpenCode again (118 MB). Under a moved `XDG_STATE_HOME`, it kept its tracked
  configs there. So attn pins `MISE_DATA_DIR`, `MISE_STATE_DIR` and
  `AQUA_ROOT_DIR` to the user's own values wherever it moves a folder. Other
  launchers that read XDG folders are not covered. `[mise 2026.9.4]`
- `opencode auth list` starts a background `opencode serve --service`, which
  ignores `OPENCODE_DB`, so attn never runs OpenCode's CLI commands to set up
  a profile. `[2.5.1]`
- A new server lists no models until its providers load, within 0.8 s of its
  address in three probes. `[2.5.1]`
- A running server watches `$XDG_CONFIG_HOME/opencode/` directly and misses
  edits to symlinked config targets; `POST /api/location/reload` returns 204,
  keeps open sessions intact, briefly lists no models while providers reload,
  and emits `provider.updated` followed by `model.updated` on `/api/event`.
  `[2.5.1]`
- `POST /api/session` with an `id` is idempotent: it answers the existing
  conversation. `GET /api/session/{id}` gives `parentID` for a subagent's
  conversation and `fork.sessionID` for a fork. The `synthetic` and `prompt`
  calls take a message `id` and skip a repeat. `[2.5.1]`
- A TUI plugin listed in the server config's `plugins` (from
  `OPENCODE_CONFIG_CONTENT`) loads in every TUI attached with
  `opencode --server URL`. Its `ctx.ui.router.current()` answers `{type:
  "home"}` or `{type: "session", sessionID}`, and `solid-js` comes from the
  host, so the bundled observer needs no dependencies. `[2.5.1]`
- An attached TUI whose server exits shows "Reconnecting" and keeps the old
  address, so attn relaunches it. `[2.5.1]`
- `GET /api/event` streams events with no replay, starting with
  `server.connected`. So on each connection attn reads where every
  conversation stands: `/session/active`, each conversation's pending
  `permission` and `form`, and its last `idle` message, whose `outcome` is
  `succeeded`, `failed` (with the provider's `error`, such as `provider.auth`
  `Unauthorized`) or `interrupted`. `[2.5.1]`
- A prompt's `delivery` is `steer` by default: it joins the running turn. With
  `queue` it waits for the turn to end. `POST /session/{id}/interrupt` stops
  the turn after it answers. `[2.5.1]`
- `POST /session/{id}/compact` during a turn is accepted and queued as a
  `steer`: the inbox delivers it when the running step ends, and it runs
  inside the same execution. So attn compacts only a conversation that
  `/session/active` does not list, and otherwise reports the compact busy.
  `[2.5.1]`
- The TUI answers attn's OSC 7501 probe and reports its own program status:
  `working`, `blocked` with `kind=permission` on an approval, and `idle` at
  the end of every turn, a failed one included. So attn keeps a failure the
  server reported over a later settled report. `[2.5.1]`
- A server killed while a tool waits for approval leaves the tool `running`.
  The next prompt marks it an error and does not run it again. `[2.5.1]`
- `session.usage.updated` totals include the title's generation; the
  session's `cost` and `tokens` hold the same totals. `[2.5.1]`
- A remote MCP server in the config's `mcp.servers` reaches the model through
  Code Mode's `execute` tool unless `codemode` is `false`, so attn sets it for
  its own server. Each `tools/call` names its conversation in
  `_meta["ai.opencode/sessionID"]`, MCP tools run with no approval, and a
  server connects at its first use. `timeout` takes `{"execution": ms}`.
  `{env:NAME}` in the config, `OPENCODE_CONFIG_CONTENT` included, reads the
  server's environment, so a plugin server's secrets stay references.
  `[2.5.1]`
- A remote server's `instructions` reach the lead and each subagent that may
  use its tools, indented in the system prompt, and stay after a compaction.
  `general` gets them; `explore` gets neither them nor the tools. A
  conversation's `synthetic` message does not reach its subagents, so attn's
  intent map stays in the server's instructions. On a running server a setting
  change reached neither the open conversation nor its new subagents.
  `[2.5.1]`
- The `shell` tool's commands get `OPENCODE_SESSION_ID`; a local MCP server
  does not. `[2.5.1]`
- A conversation's `permissions` (on `POST /api/session` and `PATCH
  /api/session/{id}`) is a list of `{action, resource, effect}` rules, and the
  last match wins over the agent's own rules. A subagent's conversation
  copies them when it is created, and the subagent tool and a server start
  continue an existing subagent conversation. "Allow always" saves a rule for
  the whole project and settles only what would ask. An allow-all rule here
  also overrides the user's `deny` rules, so attn sets no rules on a
  conversation a user sees. `[2.5.1]`
- A call a rule would ask about raises `permission.asked`, on the
  conversation or a subagent's, and waits for `POST
  /api/session/{id}/permission/{requestID}/reply` with
  `{"decision":"once"}`. A denied call raises nothing. A policy that requires
  a person (`experimental.tool.auto` denied) marks the request
  `metadata.required`, and OpenCode's own `--auto` leaves it pending; `--auto`
  covers every conversation its TUI shows, so attn does not pass it. For a
  yolo or unattended launch attn answers `once` to each request without
  `required`, those already pending when it connects included. `[2.4.5]`
- The TUI reports the terminal program status `blocked` for every pending
  request of the conversations it shows, the other sessions' tabs included. A
  request attn answers reads `blocked` for under 60 ms, which attn shows as a
  pending approval for that long. `[2.4.5]`
- `POST /api/session/{id}/generate` with `{prompt}` answers once without
  changing the conversation's history, under the agent's system prompt with
  the tools the conversation's rules do not deny. It answers `{text, tokens,
  cost}`, `tokens.input` without the cache, and a provider failure as HTTP 503
  `ServiceUnavailableError`. Before answering it connects the server's MCP
  servers once per server and folder: on a profile's server a cold call
  waited 30 s for a plugin server's timeout. Instructions given as an earlier
  message were ignored, and the same text before the input was followed. A
  server start resumes the turns in progress in its database, so a second
  server on a profile's database would run that profile's turns twice. So a
  model call runs on the calling profile's own server, with that profile's
  sign-ins: a cold call took 4.5 s and a warm one 1.3 s. It puts its system
  text before its input, denies every tool, archives the conversation, which
  hides it from the TUI's session list, and deletes it afterwards. `GET
  /api/session?archived=true` lists such a conversation while it exists, and
  attn deletes any a stopped daemon left when it starts or adopts the server.
  `DELETE /api/session/{id}` removes it and its children in 10 ms.
  `[2.5.1]`
- A model's efforts are its `variants`, which differ by provider and model,
  and many models have none. So the terminal adapter states
  `Options.ModelEfforts`. `[2.5.1]`
- OpenCode has no folder trust and no approval reviewer. An automation,
  which needs automatic approval, has its requests answered as a yolo
  session's are, and its summary's `approval_notice` says so. A session the
  user starts keeps asking, since the adapter states
  `Options.AutoApproveUnreviewed` without `Options.AutoApprove`. `[2.5.1]`

## Chat

Runs `opencode acp` over stdio (versions are OpenCode's; attn-side config
lives in `rust/attn-adapters/src/chatdef.rs`). Live turn measured:
refusals only, on a free model (no test account sign-in).

- **Tools, and instructions in the first prompt:** `initialize` states
  `mcpCapabilities.http`, no `systemPrompt`, and `_meta.steering`
  `[2.4.5]`. `session/new` cannot keep a server's tools out of Code Mode, so
  attn puts its HTTP server in `OPENCODE_CONFIG_CONTENT`, which names the
  credential by its variable. OpenCode's shell commands inherit that variable,
  as Codex's do. Plugins' servers go in `session/new`. OpenCode lists attn's
  tools after `session/new` with no turn. It has no way to take launch
  instructions in a session call, so attn puts them in front of the first
  prompt each of its sessions takes: a new chat's, and the first after a start-over. A resumed
  session took them already. Whether OpenCode follows them was not measured.
- **The intent map and subagents:** a subagent does not get its parent's
  first prompt, and does get the server's instructions, in the system prompt:
  `general` and `accept-edits-helper` both had the whole map, and with the map
  in the first prompt alone `general` had none of it. So the map stays with
  the server. When a resumed session finds other instructions, OpenCode adds
  the new ones to the conversation as a `<system-update>` and leaves the old
  ones there. A new subagent gets only the current ones. `[2.4.5]`
- **Steering:** `_session/steering` behaves as
  [codex-acp's](codex.md#turns-and-sign-in) does: `injected` into the running
  turn, and a cancel after it runs nothing more and keeps the steer's words in
  the conversation. Live turns on 2026-12-22 `[2.4.5]`. A steer that comes
  before the turn's first output can get `promptRequired`, `noRunningTurn`,
  and one sent at that output is `injected`, so attn sends a refused steer
  once more at the run's first output. Codex, Pi and agy took a steer 2 ms
  after the prompt. Probes on `s-388tcn` `[2.4.5]`.
- **A refusal ends the turn:** by design, `reject_once` is the user stopping
  the turn (`packages/core/src/session/runner/step.ts`). OpenCode fails the
  call, "The user declined this tool call", and answers the prompt
  `cancelled`. The answer to a request has no field for words, so attn ends
  the run without a failure and sends the words as the next prompt. OpenCode
  asks about parallel calls one at a time. A reject fails them all, but in 3 of 3
  probes OpenCode still sent the next request and held the prompt open until it
  was answered, so attn answers a request whose call has ended as cancelled.
  `[2.4.5]` (source, and probes on `s-dp5v3n`).
- **Modes:** its mode option lists agents. `build` asked before nothing, so
  Accept edits runs in `accept-edits`, an agent attn adds through
  `OPENCODE_CONFIG_CONTENT`: it edited on its own and asked before each of 3
  shell commands. A mode switch during a turn reached the turn's next call. A
  subagent runs under its own rules, not its parent's, so `accept-edits` may
  start only `accept-edits-helper`, which asks too. That subagent works on after
  the turn ends, and its requests come on the parent's session. The rules attn adds come
  after the user's, so in Accept edits a call the user's config denies asks
  instead; `build` keeps their denials, which is why YOLO runs in it. Probes on
  2026-12-21 `[2.4.5]`.
- **attn's tools in Accept edits:** the model calls attn's tools beside
  OpenCode's own, and a call and its request are both titled
  `<server>_<tool>`, as `attn_say`. Both agents attn adds allow
  `attn_attn_record`, `attn_skill`, `attn_ask`, `attn_tell` and `attn_say`,
  and `attn_attn_do` asks. Run on 2026-12-27 with a scripted model that called
  `attn_say` and `attn_attn_do` `[2.4.5]`.
- **A plugin's tools:** the model calls them inside OpenCode's `execute` tool,
  and OpenCode checks the rule of the inner tool. A request names only
  `execute`, and so does the call until it ends. attn never allows `execute`
  itself, which would allow every MCP tool. Run on 2026-12-22 with a scripted
  model `[2.4.5]`.
- **Going back:** OpenCode's ACP has no cut at a message, so attn asks its HTTP
  API through `opencode api --standalone`, which starts a server for one
  request. Without `--standalone` it needs the user's service on its fixed port,
  and fails when another holds that port. `POST /api/session/<id>/fork` with
  `before`, a message of type `user` or `compaction`, makes a copy that ends
  before it. Every message in the copy has a new id, so the chat goes on in the
  copy and the original stays whole for Bring back, whose marks are its ids. An
  unknown message answers 404 `MessageNotFoundError`, exit 1. OpenCode's plugin
  `opencode.fork-notice` tells the copy that the original goes on by itself,
  which is false here, so attn runs that request with a config that turns the
  plugin off. Only OpenCode's own service resumes the turns in progress when it
  starts, not a standalone server (`packages/server/src/process.ts`). The next
  turn read 98% of its input from the cache, and 99% after Bring back. Live
  turns on 2026-12-27 `[2.4.5]`.
- **A summary of the turns that leave:** asked as [Codex](codex.md) is. One took
  8.7 s and read 96% of its input from the cache. Given a rule to run a
  command before each handover note, OpenCode ran it on YOLO without asking, so
  attn cancels the summary once such a call completes. On Accept edits it asked,
  attn refused, and it wrote no summary. It says that a call runs before it asks. Live
  turns on 2026-12-27 `[2.4.5]`.
- **Compaction:** attn declares `clientCapabilities.session.compaction`.
  OpenCode then sends `compaction_update` `in_progress`, a stream of
  `compaction_summary_chunk`, and `completed` with the summary. No
  `usage_update` follows it, so the line reads "from {before} tokens"
  `[2.4.5]` (probe on 2026-12-20, `probe2-oma-output.txt` on `s-zswk8h`).
  attn puts its instructions in front of the next prompt again.
- **No sign-in needed to open:** `initialize` and `session/new` answer
  with no account, and `session/new` offers a config option of category
  `model` and none of `thought_level`, so a chat picks its model alone; a
  prompt needs `opencode auth login` `[2.4.5]`. No sign-in exists for a test account, so no live turn was run.
- **Its own login:** `initialize` lists `opencode-login`, whose
  description says to run `opencode auth login` and which is not of type
  `terminal` `[2.4.5]`, so attn runs `opencode auth login` in a
  terminal. Nothing in a session says whether it is signed in, so it lists
  as `unconfirmed`, offering its sign-in beside its models
  (`SignInUnconfirmed`).
- **Its own logout:** `opencode auth logout` logs out of a saved account,
  with an account picker when it names none `[2.4.5]` (probe on
  2026-12-10).
- **Skills:** `~/.agents/skills`, `~/.claude/skills` and
  `~/.config/opencode/skill(s)` are all listed after `session/new`
  `[2.4.5]` (probe on 2026-12-08).
- **Download:** each GitHub release names a sha256 `digest` for its
  archives, which hold one program, `opencode` `[2.4.5]`. 2.4.6 also lists
  `opencode-login` as type `terminal` with args `--login` `[2.4.6]` (probe
  on 2026-12-09).
