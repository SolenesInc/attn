# Sigma harness behavior

Sigma (named Nisse until 2026-11-14; repo `SolenesInc/sigma`). Rules for
adding claims: [Harness behavior](../harnesses.md).

## Server, protocol and authors

- **Server & socket:** one server per `SIGMA_HOME` (default `~/.sigma`) on
  `SIGMA_HOME/sigma.sock`; `sigma serve` refuses an already-served home
  `[6fb87ec]`. TUI and `sigma exec` auto-start a detached server that exits
  30 s after its last client leaves and last run settles.
- **Claude entrypoint:** a server started with `SIGMA_CLAUDE_ENTRYPOINT=attn`
  gives every Claude Code process it starts `CLAUDE_CODE_ENTRYPOINT=attn`;
  without it the entrypoint reads `sigma` `[0944c9f]` (SolenesInc/sigma).
  attn sets it on the server it starts and never in a user's own environment.
  A server from before that commit ignores it, and a server attn did not start
  (or an older attn started) keeps the entrypoint it began with.
- **Handshake & queries:** `initialize` returns `{version, protocol, readOnly,
  pid}` `[71629ed]` with protocol 9 `[3d64ab9]` (3 from `[f1bea1b]`, 4 and 5
  under Install, 6 from `[68d7c43]`, 7 from `[a079c5e]`, 8 from `[5d78542]`); builds from 43ebbba return 2, older ones 1. attn requires 9.
  From 7 every kind is named without a `pi.` or `sigma.` prefix, and a
  person's input is `input` (`assistant`, `tool_result`, `input`, `run_end`,
  `live`, `usage`) `[a079c5e]`. From 8 a conversation's jobs are the `jobs`
  document and a job's end is a `job_report` entry, each naming who runs the
  job (`by`); attn reads neither `[5d78542]`. From 9 the server serves
  `conversation/background` and `job/stop` (below), a call row whose work is
  a job carries `background`, the timeline's `state.jobs` names who runs each
  item (`by`) and lists a worker with an assignment in flight as kind
  `agent`, and the view carries the `agents` document `[3d64ab9]`. attn's
  chat tile lists the items of `state.jobs` whatever their kind and reads a
  call row's `background`; attn does not read the `agents` document.
  `conversation/list` requires a `null` payload and rejects `{}` (`Expected null`) `[43ebbba]`.
- **Authors:** every mutating RPC (`conversation/submit`,
  `conversation/interrupt`, `conversation/compact`, …) requires
  `author: {id, name}` (string or omitted fails decode) `[dff03a5]`. TUI and
  `sigma exec` read `SIGMA_AUTHOR_ID`/`SIGMA_AUTHOR_NAME`. The server ignores
  author ids, and the TUI uses them only to decide which queued prompts are
  editable/restored on interrupt `[43ebbba]`. attn runs no TUI, so it sends
  the user's name as both id and name for the user's input, and `attn` for
  its own. Conversations from before attn ran Sigma as a chat hold
  `attn-terminal:<terminal>` authors; nothing in attn reads an author back.
- **`conversation/start`:** takes the client's `id`, `cwd`, `approvals`
  (`ask` | `auto`), `provider`, `model`, `effort`, `instructions`,
  `mcpServers: [{name, description}]` and `author`. Starting with an id that
  already names a conversation answers with that one and changes nothing
  `[36be52f]`, so attn starts a chat's conversation on every launch,
  resume and reload.
- **Instructions & skills:** `conversation/start` `instructions` are fixed for
  the conversation's life (not passed to subagents; workers on the same
  provider inherit them, cross-provider workers get none) `[413f38d, a9b3461]`.
  OpenAI models read skills from `.agents/skills`, `.claude/skills`, and
  `SIGMA_HOME/skills`; Claude providers read `CLAUDE_CONFIG_DIR` (or per-provider
  `config_dir` / `env.CLAUDE_CONFIG_DIR` in `SIGMA_HOME/config.toml`)
  `[72006f8]`.

## Input, steering, interrupt and compaction

- **`conversation/submit`:** idempotent by `requestId`. `steer: true` injects
  at the next step of a running turn (or starts one if idle); approvals are
  answered only by `approval/resolve` `[a903aa0]`.
- **`conversation/interrupt`:** stops only the named conversation's run (when
  busy) or its own hosted background jobs (when idle), never crossing worker
  boundaries `[e69ff71]`. Atomically withdraws queued human inputs and returns
  their text only (images and named skills are lost when re-submitted); inputs
  arriving mid-stop are not withdrawn `[9fbd582]`. An optional `requestId`
  names the stop: the interrupted notice row carries it and the withdrawn
  inputs, with their authors, from the same commit `[de69dbb]`.
- **`conversation/background`:** moves each command call that holds the named
  conversation's run to a job and answers `{moved: [{call, job}], held:
  [{call, reason}]}`, both empty when no call holds the run. The moved call's
  row turns `status: "done"` with `background: "working"`, and the run goes
  on without its result. A held call's `reason` is a sentence for a person:
  `<harness> cannot move a running call` for a call of Claude Code or agy,
  `the <name> call runs nothing that can be moved to the background` for a
  call that is not a command `[3d64ab9]`.
- **`job/stop`:** stops the job `{conversation, job}` names from
  `state.jobs`. It fails `NoSuchJob`, `JobEnded` with the state the job
  ended in, or `CannotStopOneJob` for a job of a harness that stops only all
  of a conversation's jobs at once (agy); each failure's `message` is a
  sentence for a person. A stopped job leaves `state.jobs`, its call row
  reads `background: "stopped"`, and an inbound row `{source: "job", status:
  "stopped"}` reports it. On a worker's job it interrupts the worker's run.
  The interrupt of an idle conversation stops every job but a worker's, and
  is the only stop agy's jobs take `[3d64ab9]`.
- **`conversation/compact`:** waits for the next step or end of a running turn
  and returns `outcome: compacted | nothing_to_compact | failed | stopped`
  `[a903aa0]`.

## Status, display, entries and lineage

- **`status/watch`:** streams initial busy trees + current `shown` pairs, then
  changes per tree (`working`, approval wait, `idle` with `ended`) and
  `{_tag: "shown", author, conversation}` when a client opens `client/shows`
  (no end event; forgotten on server restart; TUI opens it once on screen)
  `[e69ff71, 40fb517]`. `conversation/list` also carries `ended`. attn
  ignores `shown`: no TUI of attn's opens `client/shows`.
- **`conversation/watch` & entries:** entry ids ascend server-wide, not per
  conversation; idle watches send nothing `[a903aa0]`. Entry types:
  `input`, `mail` (`kind: new_task|message|final_answer`),
  `forked`, `subagent`, `mcp_unlisted`, `assistant`,
  `tool_result`, `usage` (per-conversation only), `live` `[e69ff71]`.
- **Lineage (`conversation/list` `lineage.{parent,root,title,task}`):**
  - **Worker** (`start_worker`): has `lineage.task`, `lineage.root == id`, own
    status tree, takes direct input, outlives parent turns (`fork_turns: "all"`
    forks parent) `[e69ff71]`.
  - **Hosted subagent** (Claude Code subagent): no `task`, `lineage.root` is
    nearest worker or person-started root, rolls up into root's tree, refuses
    direct input (`TakesNoInput`), stops with parent `[e69ff71]`.
- **Forks (`/fork`):** emits `shown`, writes `forked` (`fork.of`,
  `fork.at` in `conversation/list`), emits no tree status until it works or
  waits `[a903aa0]`.
- **Tasks & tools:** `tasks/watch` shows only `claude.run` tasks (no task
  outlives a run). Built-in tools (`read`, `write`, `edit`, `apply_patch`,
  `bash`, `grep`, `glob`, tool search) enforce no path containment; approvals
  are per-tool (Claude Code reads outside cwd ask in `ask` mode, run in `auto`)
  `[eb70be3]`.

## Timeline

`[4f16236, fdc5c6e]`. Sigma declares the `timeline` ability, and its
`timeline/watch` and `timeline/rows` answer as the
[plugin guide](../../guide/reference/writing-harness-plugins.md)'s timeline
binding says. attn's courier carries the watch (`internal/courier`,
`internal/harness/appserver/timeline.go`).

- **Pace:** an unacknowledged watch keeps only the newest view
  (`Queue.sliding(1)`) and diffs it against what it sent. A real Sigma held
  6 s through a three-call run sent one 903-byte change after the ack. A tool
  call printing 3,000 lines changes the timeline by 5 to 15 KB at once. An idle
  conversation sends nothing after its timeline.
- **Window:** a watch without `window` holds the newest entries, at least 50
  (`min`) and at most 100 (twice `min`). Past 100, the oldest leave in one
  change that splices rows off the front and sets `before`. A fresh watch after
  the owner restarts starts at `min` again, so its `before` can be later than
  the last one held.
- **Rows:** `timeline/rows` reads a work row only with that row's `from` and
  `to`; with `work` alone it answers the conversation's last page.
- **Before the conversation exists:** `timeline/watch` fails with
  `NoSuchConversation`. A TUI-launched session's conversation exists only
  once its TUI has started, after attn's spawn has returned.

## Providers, models, ephemeral calls and cache

- **`providers/list` & `models/list`:** `models/list` includes signed-out
  providers. `providers/list` reports `health.status` (`ready`, `signed_out`,
  `unavailable`), `ephemeral` (every driver except `agy`) `[30eaeca]`, and
  `name`, what people see the provider called `[68d7c43]`.
  Claude provider health/models are cached from one Claude start until
  `refresh: true` (~0.8–1.1 s) or Sigma sign-in `[9fbd582]`.
- **Sign-in (`auth/*`):** Claude signs in only by `terminal`. `auth/start`
  answers the flow in phase `starting`, with no interaction; `auth/watch` then
  shows it `waiting` with
  `{_tag: "terminal", command: [<claude executable>, "auth", "login"], env}`,
  with `env` the provider's own from `SIGMA_HOME/config.toml`. A running sign-in
  or install holds the server's lifetime past the 30 s idle grace until it ends
  or is cancelled `[d546437]`; a stalled download fails after Bun's 360 s
  fetch timeout (measured on Bun 1.4.4), ending that hold. The flow ends
  only on `auth/respond` `terminal_exited`; success clears Claude's cached
  health. agy signs in by `paste_code`: `waiting` shows `{_tag: "paste_code",
  url}` and `auth/respond` takes `{_tag: "code", text}`. ChatGPT (`openai`)
  signs in by `browser`: the browser calls back to 127.0.0.1 on the server's
  machine, or `auth/respond` takes `{_tag: "callback", url}`, the address a
  browser elsewhere ended on `[b1777af]`. `auth/respond` answers `{accepted,
  message?}`; a stale or cut-off address, or one from another sign-in, is
  refused with a message for the person and the sign-in keeps waiting
  `[965e71c]`. A sign-in lasts while a connection that called `auth/start` for
  it is open and ends `cancelled` once they have all closed `[68d7c43]`, so attn
  starts it on the server connection it keeps and holds that until the sign-in
  ends. A run that ends because its provider is signed out, a compaction
  included, names `reason: "signed_out"` and the provider on its end row
  `[b1777af]`. Protocol 6. `auth/watch` streams one `AuthState` per item: each
  provider's last sign-in state, then every change `[ee11f13]`.
- **Install (`install/*`):** with no agy on its PATH, `providers/list` shows
  agy `not_installed` with `canInstall`; `install/start` downloads Google's
  agy, checks its sha512 and moves it into `SIGMA_HOME/runtime/agy`, and an agy
  on PATH always wins. Over a program already there it answers `downloading`
  and ends `succeeded` with no download. Each start gets a new `install` id,
  `install/watch` streams states as `auth/watch` does, `install/cancel` stops
  only a download, and a failed, cancelled or interrupted install leaves no
  program `[e252627, b981990]`. Protocol 4. agy updates itself in place, so
  Sigma never downloads over one that is there. Sigma never removes a program
  it installed: `install/remove` and `canRemove`, added in protocol 5, are
  gone again `[3c47d5f]`, with the protocol still 6.
- **Unlisted models:** a provider takes models `models/list` leaves out.
  Claude's list omits Claude Code's `default` alias, and
  `conversation/select_model {provider: "claude", model: "default"}` succeeds
  and stays on the conversation `[de98c78]`.
- **`ephemeral/run`:** runs one tool-free prompt committing nothing to
  `conversation/list` or `usage/get`; supports concurrent calls; errors tag
  `EphemeralFailed`, `UnknownProvider`, `UnknownEffort`, `ReadOnlyServer`
  `[43ebbba]`.
- **Prompt cache lifetime:** ≥1 hour on both `claude` (1h cache only) and
  `openai` (tested to 75 min) `[eb70be3]`.
- **Testing without an account:** set `SIGMA_MODEL_SCRIPT` (JSON step list) and
  model `script/script-code-mode` to drive Sigma's own loop `[a903aa0]`.

## attn tools over MCP

`[69daaf7, e69ff71, f6be0c3]`

- `mcp/register {name, url, headers}` holds the registration and headers in
  memory for the stream's life (never written to disk). New conversations name
  servers via `--mcp-server <name>=<desc>` or `conversation/start`
  `mcpServers`; attn uses `mcpServers`.
- Sigma lists tools once at conversation start and stores them in `agent`
  (inherited by subagents and forks; failures record `mcp_unlisted` and
  give no tools for the conversation's life).
- Every bash call, Claude/`agy` process, and MCP request carries the tree root
  in `SIGMA_ROOT_CONVERSATION` / `Sigma-Root-Conversation` (MCP clients are
  keyed by tree root).
- On the Claude path, Sigma passes MCP `initialize` `instructions` into
  `# MCP Server Instructions` (on Sigma's own OpenAI loop, only in
  `describeNamespace()`), so appending attn's map to conversation
  `instructions` delivers it twice on the Claude path.
- **Tool results `[2ebc9c6, de98c78]`:** the model reads the text and image
  blocks, and the JSON of `structuredContent` only when there is no content. On
  Sigma's own loop an image goes as an `input_image` (pi-mcp 1.5.2), and on the
  Claude path Sigma passes the result to Claude Code unchanged. pi-mcp cuts
  text past 20 KiB to its first and last 10 KiB around `…N chars truncated…`,
  under a `Warning: truncated output` header, and saves nothing (pi-mcp 1.5.2,
  read from the source); images pass whole. Code-mode
  programs read only a result's text, or `structuredContent` when the tool has
  an `outputSchema`, never its images.
- HTTP 401/errors surface up to 500 chars of the server body in
  `mcp_unlisted` / tool error `[f6be0c3]`.
