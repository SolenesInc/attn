# Writing a harness plugin

A harness plugin adds an agent harness to Attn. Once the plugin is installed,
the harness shows in the new-agent launcher, and in `attn delegate --agent`
when it takes an initial prompt, and Attn launches it in a terminal like Claude Code and Codex. Attn needs no change and
no restart. You write a harness driver in TypeScript with
[`@victorarias/attn-plugin`](https://www.npmjs.com/package/@victorarias/attn-plugin),
or in any language that speaks the JSON-RPC described below. A plugin can also
declaratively bundle modules, agent skills, and MCP server configs in
`attn-plugin.toml`, either on its own without a plugin process or alongside a
driver. See [Declarative bundles: modules, skills and MCP servers](#declarative-bundles-modules-skills-and-mcp-servers).

What you need: `bun` on the machine that runs the Attn daemon, and an Attn
daemon built from source revision `13595cac6922bb7b2d3d89d62e4879be500f7aa3`
or later. No release carries that revision yet, so an older daemon refuses the
registration with `unsupported driver capability "attributed_input"`,
`"safe_during_question"` or `"compaction"`, and the SDK turns that refusal into
the revision to upgrade to. A terminal-only plugin that declares none of those
runs on any API 7 daemon. Declaring `agent_tools` needs a daemon built from
revision `327521b2fb82f71a2f146f51b9aa6a85b18fb969` or later.

## From nothing to a running harness

The checkout's `examples/plugins/sample-harness` is a complete plugin. It runs
a local echo agent, takes direct input, and has no outside dependency. To make
your own from it:

```bash
cp -R examples/plugins/sample-harness my-harness && cd my-harness
# In attn-plugin.toml, change name to your plugin's name, such as "my-harness".
# In src/index.ts, change harnessId to your harness's ID, such as "my-agent".
attn plugin install .
```

The plugin's name and the harness's ID are two things: the name is the
installed folder and what `attn plugin remove` takes, and the ID is what the
launcher shows. Install runs `bun install` in a copy, so `package.json` has to
name a version of `@victorarias/attn-plugin` that exists. `attn plugin install`
also takes a `.tgz` archive or a Git URL. Use `attn plugin link .` while you
develop, so Attn runs your directory in place, and `attn plugin reload
my-harness` to pick up a change. [Replace, reload and update](#replace-reload-and-update)
says how each works while sessions run.

Open the launcher with Cmd+N. Your ID is a choice in the "Session agent" group.
`attn delegate --agent my-agent` starts it from a shell, and
`attn settings set new_session_agent my-agent` makes it the harness the launcher starts with.
Attn runs the argv your `spawn` handler returned, in the terminal, in the
folder you picked.

The ID is yours to choose: lowercase letters, numbers, hyphens and underscores,
starting with a letter or number. The built-in names `claude`, `codex`, `opencode`, `agy`, `pi`, and `shell` are taken. Two plugins cannot
register one ID.

## What the plugin declares

One call registers the harness. A handler you provide switches its capability
on, and a harness that leaves a handler out simply does not have that
capability: Attn never calls it and never offers it.

```ts
import { AttnPluginClient, accepted, deferred } from "@victorarias/attn-plugin";

const client = new AttnPluginClient({ version: "0.1.0" });

client.driver({
  id: "my-agent",
  attributedInput: true,
  spawn: (launch, run) => ({ argv: ["my-agent", "--cwd", launch.cwd] }),
  deliver: async (input, run) => {
    const taken = await submitToMyAgent(input.conversation_id, input.input_id, input.text);
    return taken ? accepted() : deferred();
  },
});

await client.connect();
```

| You provide | Capability | Attn then |
|---|---|---|
| `spawn` (required) | | starts the harness with the argv, `env` and `cwd` you return |
| `resume` | `resume` | resumes a closed session and runs `attn agent reload` |
| `resumeAvailable` | `resume_availability` | checks that a conversation still exists before offering a resume |
| `models` | `model_discovery` | lists the harness's models in Settings |
| `deliver` | `message_delivery` | hands annotations, messages and compaction notices to the plugin instead of typing them |
| `compact` | `compaction` | compacts the conversation before a session closes itself with `--compact` |
| `attributedInput: true` | `attributed_input` | tells `deliver` who is speaking and which conversation it is for |
| `safeDuringQuestion: true` | `safe_during_question` | delivers text while a permission question that came during a turn is open, because your `deliver` cannot answer it |
| `yolo`, `initialPrompt`, `modelPin`, `effortPin`, `launchInstructions` | the same names, in snake case | passes `yolo`, `initial_prompt` (needed to delegate to the harness), `model`, `effort` and `instructions` to `spawn` and `resume` |
| `modelEfforts` | `model_efforts` | with `effortPin`, sends no `effort` when a launch names no model, and sends its default `medium` only to a model whose `effort_levels` list it. Declare it when each model has its own efforts |
| `stateReporting` | `state_reporting` | takes the launch's state only from `run.state` and stops inferring it from the terminal, so report every start and end of a turn |
| `pullRequestReporting` | `pull_request_reporting` | with `launchInstructions`, leaves out the instruction that tells the agent to report its own pull requests |
| `agentTools: true` | `agent_tools` | passes `agent_tools`, attn's MCP server, to `spawn` and `resume`, as [Give the harness attn's tools](#give-the-harness-attns-tools) describes |

`attributedInput`, `safeDuringQuestion` and `compact` need `deliver`. The SDK
refuses an invalid declaration when you call `client.driver`. Attn still
accepts the capabilities `classifier` and `pending_approval` from older
plugins, and does nothing with them.

`client.handle(...)` for worktree hooks stays separate. A plugin can declare
both, and a driver adds nothing to the `hello` surfaces.

### Where your harness finds skills

Attn's own delegation roles tell the agent to load the attn-workflow skill.
Attn installs that skill only where your harness finds user skills, so it
refuses those roles on a harness whose driver doesn't say where that is. Your
users' own roles and the fallback start either way. Declare each home whose
`skills` folder your harness reads with `skillDirs`, from SDK 0.5.0:

```ts
client.driver({
  id: "my-agent",
  spawn,
  skillDirs: [{ homeEnv: "MY_AGENT_HOME", defaultHome: ".my-agent" }],
});
```

The folder is `$homeEnv/skills`, or `~/defaultHome/skills` when `homeEnv` is
unset or empty. Attn reads the variable from its own environment and your
login shell's. `defaultHome` is absolute, or
relative to your home. When a harness reads skills from several homes, such as
one per model provider, list each one. Attn keeps attn-workflow in each folder matching its
own copy: when your driver registers, when roles are added, and before each
launch of one of its roles. While the Attn Stack is on (**Settings → Skills**), it
keeps the Attn Stack's `a-*` skills there too. A daemon released before `skillDirs` ignores it
and keeps refusing those roles.

### Your harness's logo

Attn draws your harness's mark next to its sessions and before its name in the
launcher. Give it with `logo`: an SVG body drawn in `currentColor`, inside a
square view box whose side is `view`. Attn colors it with the session's state, so leave colors out.

```ts
client.driver({
  id: "my-agent",
  spawn,
  logo: { view: 24, body: '<circle cx="12" cy="12" r="9" fill="currentColor"/>' },
});
```

Attn refuses the registration when `view` is zero, negative or not a finite
number, or when `body` is over 64 KiB. Without a logo, attn draws its generic
mark. A daemon released before logos ignores the field.

### Give the harness attn's tools

attn serves five tools as an MCP server: `attn_record` and `attn_do` run a
JavaScript script in which each attn command is a function, `attn_record` when
no command in the script acts and `attn_do` when one does, and `ask`,
`tell` and `skill` are commands themselves. With `agentTools: true`, from SDK 0.6.0,
`spawn` and `resume` receive `agent_tools`. Without the declaration the field
is absent and the agent uses the attn CLI. A harness that declares `agentTools` also gets attn's
messages to its agent, such as a delegation's brief or a seed update, with
each command written as a call.

`agent_tools` is `{url, credential, description}`. Give it to the harness however the harness
takes an MCP server: a Streamable HTTP server at `url`, with the header
`Authorization: Bearer <credential>` on every request. The credential belongs
to the terminal, not to one conversation: each call acts as the session the
terminal shows at that moment, so after the agent clears or resumes into
another conversation, its calls act as that conversation's session. The
credential lasts while the terminal does. Pass it in `env`, never in `argv`:
any local user can read a process's arguments, while its environment is the
user's own. `examples/plugins/sample-harness` passes the endpoint to its
harness in the environment, and the harness's `/tool <name> <json>` line calls
a tool. `description` is one line saying what the tools are for, for a harness
that lists its servers before it reads them. The server's `instructions` hold
attn's intent map, the text that says which command serves each need. attn ends
a script at 50 seconds, so give a call a longer timeout than that.

When your driver also declares `launchInstructions`, a launch that carries
`agent_tools` gets launch `instructions` without the CLI teaching of the
command families the tools teach, because the intent map teaches them. Show
your agent the server's `instructions`, or it learns those families from
neither.

A daemon built before `agent_tools` refuses the registration, and the SDK
names the build to upgrade to.

## What happens at launch

A **launch** is one start of the harness in one terminal. The SDK and the wire
call it a run (`run_id`). Attn picks the launch's input route when it starts the
launch, from the registration of that moment:

- With `deliver`, the launch is **direct**. Annotations and messages go to your
  handler, never to the terminal. Your keystrokes in the terminal still reach
  the harness. While your plugin is down, Attn holds automatic input until the
  plugin is back, and it never types it into the terminal instead. That holds
  after a daemon restart.
- Without `deliver`, the launch is **terminal-only**. Attn types the input.

`deliver` returns custody, not completion. Return `accepted()` only after the
harness holds the text. When Attn asks again with the same `input_id`, return
the same answer and submit nothing: the harness keeps the receipt, because the
plugin may have restarted in between. With `attributedInput`, compare
`conversation_id` with the conversation the launch shows before you accept, and
return `targetEnded()` when they differ. Other answers: `deferred()` for "try
again later", `rejected(reason)` for "never".

`voice` is `"user"` for an annotation, a typed conversation and a ring of the
user's words, and `"attn"` for everything else, such as a ring with a notice. A harness that tells its model who is speaking uses it.

A plugin tells Attn what a launch is doing with the `run` object:

```ts
await run.reportMetadata({ conversationId }, { resumeSessionId: conversationId });
await run.state("working");
await run.state("idle");
```

`resumeSessionId` is the harness's own conversation ID. Report it first:
`attributedInput` and `compact` wait until a launch has one. Reports during
`spawn` are queued and applied once the terminal is up, except
`run.pullRequest`, which Attn refuses until then. The `run` object numbers
the reports for you.

## When the plugin restarts

Attn restarts a plugin that exits, crashes, loses its connection for more than
five seconds or has not connected 60 seconds after it started. The harness keeps
running in its terminal. On every connection `client.connect()` gives `recover`
the launches Attn still holds for the plugin. Rebuild what you keep in memory
before `recover` returns. The SDK then registers the driver, and Attn can
deliver input again. The sample keeps nothing in memory: its socket path comes
from the `run_id`, and the harness deduplicates input by ID.

## Replace, reload and update

These commands restart the plugin the same way, without closing the sessions it
drives:

- `attn plugin install <source>` and `attn plugin link <dir>` replace an
  installed plugin of the same name, so one command switches between a copy and
  a linked checkout.
- `attn plugin reload <name>` runs `bun install` in the installed plugin (when
  it has a `[plugin]` process) and restarts or refreshes it from its current
  files. `--no-install` skips `bun install`.
- `attn plugin update <name>` installs a copied plugin again from the
  directory, archive or Git URL it was installed from. `attn plugin list` shows
  that source. A linked plugin has none: reload it instead.

To turn an installed plugin off without deleting its files, run
`attn plugin disable <name>`. Attn stops its process if it has one and withdraws
its declared modules, skills, and MCP servers. Disable refuses a plugin that owns
an active driver run. Run `attn plugin enable <name>` to
turn it back on.

Both commands act on the plugin installed on the machine you run them on.
Disabling it on an outpost withdraws its skills and MCP servers from agents
there. Modules and agent launches come from the home, so disabling it at the home
also removes its modules for outpost agents and stops outposts from starting its
harness.

Settings → Plugins offers them as buttons: Reload on a linked plugin, Update on
a copied plugin whose source Attn recorded (which the card shows), and Disable
or Enable on each installed plugin.

When a command replaces a running plugin, it answers once the new plugin has
connected and registered the harness of every session it still drives, so those
sessions take input again. A first install answers once the plugin is installed
and started.

A replacement or update is taken back when the new plugin exits or loses its
connection first, has not connected 60 seconds after it started, or has not
registered one of those harnesses 60 seconds after it connected: Attn restores
the previous copy, restarts it, and the command fails with the reason. A reload
has no previous copy to restore, so only the command fails: a plugin that stays
connected keeps running, and Attn restarts any other as
[When the plugin restarts](#when-the-plugin-restarts) says.

The restart reaches only the plugin's own process. Code the harness loaded from
the plugin's folder, such as an extension a TUI agent runs in its own process,
keeps the version it loaded until its session reloads or a new session starts.

`attn plugin remove` still refuses a plugin that owns a running session.

## Declarative bundles: modules, skills and MCP servers

A plugin that only ships modules, skills or MCP servers needs no `[plugin]`
entrypoint and no runtime dependency. Leave `[plugin]` out of `attn-plugin.toml`
and declare at least one of `modules`, `skills` or `mcp_servers`:

```toml
name = "acme-kit"
version = "0.1.0"
attn_api_version = 7
description = "Acme dashboards, skills and MCP tools"

skills = ["skills"]

[[modules]]
name = "acme-status"
path = "modules/status"

[[mcp_servers]]
name = "acme-api"
description = "Query Acme incidents and deployments"
url = "https://mcp.acme.example/v1"

[mcp_servers.headers]
Authorization = "Bearer ${ACME_API_TOKEN}"

[[mcp_servers]]
name = "acme-local"
description = "Inspect local Acme config"
command = "bin/acme-mcp"
args = ["--stdio"]

[mcp_servers.env]
ACME_ENV = "${ACME_ENV}"
```

Attn starts no subprocess and runs no `bun install` for a declarative-only
plugin. `attn plugin list` reports it as `runtime_state: "loaded"` and
`health_status: "healthy"`, and lists its declared `surfaces` (`mcp`, `skills`,
`modules`). A process plugin with `[plugin]` can declare the same sections too.
When two enabled plugins declare the same module, skill, or MCP server name, the
higher-priority plugin wins. Every declared path must stay inside the plugin
directory. Symlinks pointing outside the plugin directory are refused at load
time.

- **Modules (`[[modules]]`)**: each entry takes a valid module `name` and a
  relative `path` to a folder with `module.toml`, checked when the plugin loads.
  The folder cannot contain symlinked directories, and its files cannot exceed
  4 MiB. A built-in module takes precedence over a plugin module of the same
  name. Enabled plugin modules run while **Modules** is on in **Settings →
  Experimental** (any declared programs stay stopped until started with
  `attn module start`, and stop in `changed` if a plugin update modifies them).
  `attn module ls` lists them, and `attn module open` opens a tile screen. A
  plugin module follows plugin updates as version `0` until you install a
  profile copy: copy its files with `attn module fork <name>`, edit the copy,
  and run `attn module install <folder>` (then `attn module reload <name>` for
  later edits). `attn module restore <name>` switches back to the plugin's
  version `0`. Disabling or uninstalling the plugin removes any unmodified
  plugin module.
- **Skills (`skills`)**: a list of relative directories inside the plugin, each
  holding `<skill>/SKILL.md` subdirectories without symlinks (they cannot shadow
  `attn` or Attn's bundled workflow skills). Attn syncs enabled plugin skills
  into every available harness's user skills directory and tracks the files it
  wrote. An executable script stays executable. Disabling or uninstalling the plugin removes only the unmodified files
  Attn installed, leaving user-authored and user-edited skills untouched.
- **MCP servers (`[[mcp_servers]]`)**: each entry takes a `name` (alphanumeric,
  hyphens, and underscores; `"attn"` is reserved), an optional `description`,
  and either an HTTP `url` (with optional `headers`) or a stdio `command` (with
  optional `args` and `env`). A relative `command` containing a path separator
  resolves inside the plugin directory. Header and environment values accept
  `${ENV_VAR}` references resolved from the user's environment without placing
  secrets in process `argv`. Enabled servers are offered to interactive sessions
  on Claude Code (`--mcp-config`), Codex (`mcp_servers.*` in each conversation's
  config) and OpenCode terminals (the `mcp` servers of the profile's OpenCode
  server), and omitted on headless or tool-free runs. Codex
  leaves out a plugin server whose name the user's own Codex configuration
  already has, in `config.toml` or in a trusted project's `.codex/config.toml`.
  Codex would otherwise merge the two and send the user's token to the plugin's
  URL. The user then does not get that plugin tool in Codex, and
  `attn debug daemon-log --grep 'left out'` says why.

## The wire, for any language

Attn starts an installed plugin with these environment variables:
`ATTN_SOCKET_PATH`, a Unix socket path; `ATTN_PLUGIN_NAME`, the manifest's
name; `ATTN_PLUGIN_GENERATION`, a token to send back in `hello`; and
`ATTN_PLUGIN_DATA_ROOT`, a folder that is yours to write. A plugin built
without the SDK uses `kind = "executable"` and `path` in `attn-plugin.toml`
instead of the Bun `entrypoint`.

The connection carries JSON-RPC 2.0, one message per line, both ways at the
same time. A message with a `method` is a request, and a message with only an
`id` answers one. Attn can send a request while yours is still waiting, so
route by shape.

Plugin to Attn, once per connection, in this order:

```json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"name":"my-harness","version":"0.1.0","attn_api_version":7,"generation":1}}
{"jsonrpc":"2.0","id":2,"method":"driver.register","params":{"agent":"my-agent","display_name":"My Agent","capabilities":{"resume":true,"message_delivery":true,"attributed_input":true}}}
```

`hello` returns `{"ok":true,"active_runs":[{"session_id":"…","run_id":"…","metadata":…, "seq":7}]}`.
Restore those runs before you send `driver.register`. Attn can send driver
requests as soon as it processes the registration, before it answers the call.
`driver.register` also returns the active runs for older clients. An older
daemon omits `active_runs` from `hello`; on that daemon, defer input while you
recover the runs from `driver.register`, then register again to resume delivery.
`session_id` is the terminal ID throughout the plugin wire. It is not the ID of
an Attn session or of a native conversation. A capability name Attn does not
know, or one that needs `message_delivery` without it, is refused.

`skillDirs` is `skill_dirs` on the wire, a list of objects with
`default_home` and optional `home_env`. `logo` is `{"view": 24, "body": "…"}`.

Attn to plugin, each answered with a result or a JSON-RPC error:

| Method | Params | Result |
|---|---|---|
| `attn.health` | `now` | `{"ok":true}` or `{"ok":false,"message":"…"}`, every 15 seconds |
| `driver.spawn`, `driver.resume` | `agent`, `session_id`, `run_id`, `cwd`, and when set `label`, `executable`, `yolo`, `model`, `effort`, `initial_prompt`, `metadata`, `resume_session_id`, `instructions`, `agent_tools` | `{"argv":["…"],"env":{…},"cwd":"…"}` |
| `driver.resume_available` | `conversations`: `agent`, `cwd`, `resume_session_id` | `{"availability":[` the same fields plus `available` and `reason` `]}` |
| `driver.models` | `agent` | `{"models":[…],"detail":"…"}` |
| `driver.deliver_message` | `session_id`, `run_id`, `input_id`, `text`, and with `attributed_input` `voice` and `conversation_id` | `{"ok":true}`; `{"ok":false,"status":"deferred"}`; `{"ok":false,"status":"rejected","reason":"…"}`; `{"ok":false,"status":"target_ended"}` |
| `driver.compact` | `session_id`, `run_id`, `input_id`, `conversation_id`, empty `text`, and `voice:"attn"` with `attributed_input` | `{"ok":true}`, then a `session.report_compaction` |
| `driver.session_closed` | `session_id`, `run_id`, `reason`, and when known `exit_code`, `signal` | `{"ok":true}` |

A method for a capability you did not declare never arrives.

Each `driver.models` entry has `harness` (your `agent`) and `id`, and may have
`provider`, `tier_name`, `name`, `description`, `effort_support`, `effort_levels`,
`access`, `one_shot` and `detail`. The `id` is the exact name Attn sends back
as `model` in `driver.spawn`, `driver.resume` and background calls. Keep it
unique among your models: when a list repeats one, Attn keeps the first entry.
Attn never adds the provider to an `id` or splits one. `provider` only groups
models in the pickers, so when several providers offer one model, give each
its own `id`, such as `openrouter/deepseek-v4` and `fireworks/deepseek-v4`.
`tier_name` is the model's own exact name, which Attn's built-in intelligence
tiers recognize, such as `claude-opus-5` for `anthropic/claude-opus-5`. Without
it, the tiers look at the `id`. Attn reads the older name `family` too. Set `default: true` on the model your harness runs when Attn sends
no `model`, and `default_effort` on each model to the effort it runs at when
Attn sends no `effort`: the pickers select them for a route that names none.
List only exact versions. Leave out a name such as `auto` or `latest` that runs
a different model over time, because Attn saves and shows the `id` as the model
that runs.

Plugin to Attn, for a run you launched:

| Method | Params |
|---|---|
| `session.report_state` | `session_id`, `run_id`, `seq`, `state` (`unknown`, `working`, `pending_approval`, `waiting_input`, `idle`) and optionally `only_if_unknown` |
| `session.report_stop` | `session_id`, `run_id`, `seq`, `verdict` (`idle`, `waiting_input`, `unknown`) |
| `session.report_metadata` | `session_id`, `run_id`, `seq`, `metadata` (any JSON), optionally `resume_session_id` |
| `session.report_transcript_path` | `session_id`, `run_id`, `path` (absolute) |
| `session.report_title` | `session_id`, `run_id`, `title` |
| `session.report_prompt` | `session_id`, `run_id`, `text` |
| `session.report_pull_request` | `session_id`, `run_id`, `url` |
| `session.report_compaction` | `session_id`, `run_id`, `input_id`, `conversation_id`, `outcome` (`completed`, `busy`, `failed`), optionally `reason` |
| `attn.classify_stop` | `session_id`, `run_id`, `assistant_text`; returns `{"verdict":"…"}` |

`seq` is a number above zero that grows with each report of one run. Start at
1 for a new run and continue from `active_runs[].seq` for a run you got back
from `hello`. Attn ignores a report whose `seq` is not newer and
refuses a report from a plugin that does not own the run.
