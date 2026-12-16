# `@victorarias/attn-plugin`

TypeScript SDK for attn plugins. A plugin adds a harness to attn, hooks worktree
creation, or both, over the plugin socket attn gives each installed plugin.

The SDK uses plugin API 7. Declare `attn_api_version = 7` in the plugin manifest
and run it with a daemon supporting that API. Older API declarations are
rejected at manifest or handshake validation. Driver capabilities
`attributed_input`, `safe_during_question` and `compaction` need an attn daemon
built from source revision `13595cac6922bb7b2d3d89d62e4879be500f7aa3` or
later. On an older daemon `connect()` fails and names that revision.

```bash
bun add @victorarias/attn-plugin
```

`attn guide writing-harness-plugins` covers installing a plugin, how attn runs
a harness, and the JSON-RPC wire for plugins written in other languages. The
repository's `examples/plugins/sample-harness` is a complete installable
harness.

## Add a harness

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

`client.driver` is the one registration call; a client registers one harness.
The ID is lowercase letters, numbers, hyphens and underscores. Set optional
`displayName` to the name people should see while keeping the stored ID stable.
The harness shows in attn's picker once `connect()` succeeds.

The handlers you pass decide what attn offers. The SDK registers exactly the
capabilities the handlers and promises imply, and attn never calls a handler
you left out.

| Option | Capability | Notes |
|---|---|---|
| `spawn(params, run)` | | Required. Returns `{ argv, env?, cwd? }`. |
| `resume(params, run)` | `resume` | Same shape as `spawn`; `params.resume_session_id` or `params.metadata` names the conversation. |
| `resumeAvailable(conversations)` | `resume_availability` | Needs `resume`. Returns one `{ ..., available, reason? }` per conversation. |
| `models()` | `model_discovery` | Returns `{ models, detail? }`. |
| `deliver(input, run)` | `message_delivery` | Direct input. Return `accepted()` only after taking custody. |
| `compact(input, run)` | `compaction` | Needs `deliver`. Return `accepted()`, then `run.compaction(...)`. |
| `attributedInput` | `attributed_input` | Needs `deliver`. `input.voice` is `"user"` or `"attn"`; `input.conversation_id` names the target. |
| `safeDuringQuestion` | `safe_during_question` | Needs `deliver`. Promise that delivered text cannot answer a permission question. |
| `yolo`, `initialPrompt`, `modelPin`, `effortPin`, `launchInstructions` | same, in snake case | Promise that `spawn` and `resume` honor the matching parameter. |
| `modelEfforts` | `model_efforts` | With `effortPin`: each model has its own efforts, so attn sends no `effort` when a launch names no model, and its default `medium` only to a model whose `effort_levels` list it. |
| `stateReporting` | `state_reporting` | The plugin reports state through `run.state`; attn stops inferring state from the terminal, so report every start and end of a turn. |
| `pullRequestReporting` | `pull_request_reporting` | With `launchInstructions`, attn leaves out the instruction that tells the agent to report its own pull requests. |
| `sessionClosed(params)` | | Notification that a run ended. |
| `recover(runs)` | | Called on connection with the runs attn still holds, before the driver handles requests. |
| `health()` | | Answers `attn.health` with `{ ok, message? }`. Defaults to `{ ok: true }`. |

`deliver` and `compact` return `accepted()`, `deferred(reason?)` for a temporary
refusal, `rejected(reason)` for a permanent one, or `targetEnded()` when the
conversation changed. A repeated `input_id` must get the same answer without a
second submission; the harness owns that receipt.

`run` reports what a launch does. Each call carries the run's next sequence
number, and `recover` hands back runs with their sequence continued.

```ts
await run.reportMetadata({ conversationId }, { resumeSessionId: conversationId });
await run.state("working");
const verdict = await run.classifyStop(lastAssistantText);
await run.stop(verdict);
await run.transcriptPath("/abs/path/transcript.jsonl");
await run.title("Refactor session titles");
await run.prompt("Fix the checkout retry queue");
await run.pullRequest("https://github.com/owner/repo/pull/1");
await run.compaction({ inputId, conversationId, outcome: "completed" });
```

Report the harness's own conversation ID with `resumeSessionId` first:
attributed input and compaction wait for it. Reports sent while `spawn` or
`resume` is still running are queued, except `run.pullRequest`, which attn
refuses until the launch is up.

Attn supervises installed plugin processes. A clean exit, a crash, a connection
loss longer than five seconds, or no connection 60 seconds after the plugin
started triggers a restart with bounded backoff. Rebuild in-memory state from
durable sources in `recover` before it returns. A harness
started by a driver keeps running while its plugin restarts, and attn holds
direct input until recovery finishes.

## Say where the harness finds skills

From SDK 0.5.0, `client.driver({ ..., skillDirs })` names the homes whose
`skills` folder the harness reads user skills from, such as
`[{ homeEnv: "MY_AGENT_HOME", defaultHome: ".my-agent" }]`.
Attn installs the attn-workflow skill there for its own delegation roles, and
refuses those roles on a harness that declares none.

## Give the harness attn's tools

From SDK 0.6.0, `client.driver({ ..., agentTools: true })` asks for attn's MCP
server. While the user has attn's tools on, `spawn` and `resume` receive
`agent_tools`: `{url, credential, description}`. The guide's "Give the
harness attn's tools" says how the harness uses them.

## Hook worktree creation

```ts
import { AttnPluginClient, decline, handled } from "@victorarias/attn-plugin";

const client = new AttnPluginClient({ version: "0.1.0" });

client.handle<"worktree.create">("worktree.create", async (params) => {
  if (!params.main_repo.includes("example")) {
    return decline();
  }
  return handled({ path: "/tmp/example-worktree", branch: params.branch });
});

client.handle<"worktree.after_create">("worktree.after_create", async (params) => {
  await bootstrapRepo(params.path);
});

await client.connect();
```

`client.handle(...)` is the declaration point for worktree surfaces: `connect()`
puts every registered surface in the `hello` handshake. A plugin can use
`client.handle` and `client.driver` together; they register independently.
`examples/plugins/worktree-deps-hook` is a complete worktree plugin.

attn waits 2 minutes for a `worktree.create` answer and 30 seconds for the other
worktree surfaces, then reports the operation as failed. A handler that takes
longer declares its own limit, from SDK 0.4.0:

```ts
client.handle("worktree.create", createWorktree, { timeoutMs: 10 * 60_000 });
```

The limit must be more than 0 and at most 30 minutes, or attn refuses the
plugin's `hello`. An attn daemon released before this option ignores it and
keeps the defaults.

A handler can be asked again about the same worktree. A session that starts in
a new worktree makes it as steps of its launch: one step per
`worktree.before_create` handler, then the worktree, then one step per
`worktree.after_create` handler. On another machine, the worktree step runs the
handlers there inside it. A step that was running when the daemon stopped runs
again after it restarts, and Retry on a failed step runs that step and the ones
after it. When a retry or a restart finds the worktree it already made, every
`worktree.after_create` handler runs again. Make each handler safe to repeat.
When `worktree.create` is asked again for a worktree it already made, answer
with that worktree.

## Keep a worktree restorable

attn can remove an idle worktree and put it back when work returns to it. It
saves the checkout's files and Git state itself. A plugin that sets a worktree
up, through `worktree.create` or `worktree.after_create`, keeps the worktree on
disk unless it also handles `worktree.capture` and `worktree.restore`, from SDK
0.11.0. Handling creation or deletion alone does not promise that the setup can
be made again. Register both handlers or neither; `connect()` refuses one alone.

```ts
client.handle<"worktree.capture">("worktree.capture", async (params) => {
  return handled({
    setup: { lockfile: await hashLockfile(params.path) },
    rebuildable: [{ path: "node_modules" }, { path: ".env", from: `${params.main_repo}/.env` }],
  });
});

client.handle<"worktree.restore">("worktree.restore", async (params) => {
  await install(params.path, params.setup);
  await copyFile(`${params.main_repo}/.env`, `${params.path}/.env`);
  return handled({});
});
```

`worktree.capture` receives `main_repo`, `path`, `branch` and `tip`, the commit
the worktree is at. It must only read. It answers the `setup` to keep, which
must hold no secrets, and the ignored entries its restore makes again, as
paths inside the worktree. A file needs `from`, an absolute path to a file
holding the same bytes now; restore must copy it back from there. A directory
is only checked to come back: attn drops it only when its own rule already
would, as for a dependency directory such as `node_modules` with its package
manager's state inside and its manifest beside it. attn never follows a link to
reach an entry. An ignored entry that no plugin and no build rule makes again
keeps the worktree. A `decline` or an `error` keeps it too, and
so does a plugin that set the worktree up but is not connected.

`worktree.restore` receives the same fields plus the captured `setup`. It runs
after attn has put back the worktree's files, sparse selection and index, so
dependency steps can read them, and before anyone starts in it. Anything but
`handled` takes the worktree back out and leaves it saved for the next use to
try again. After the handlers run, attn checks the worktree's files still match
what it saved and each `from` file holds its source's bytes. A source that
changed since the worktree was saved is copied as it is now, and attn says so
when it offers the return. A source that is gone keeps the worktree saved. The `worktree.after_create` hooks do
not run on a worktree put back this way.

attn waits 30 seconds for `worktree.capture` and 2 minutes for
`worktree.restore` by default. A restore can run again for the same worktree,
after a failure or a daemon restart. Make it safe to repeat, and reuse
installed packages and build stores rather than rebuilding them.

## Connection

Managed plugins get `ATTN_SOCKET_PATH` and `ATTN_PLUGIN_NAME` from attn, plus an
`ATTN_PLUGIN_GENERATION` token that the SDK returns in the handshake. Manually
launched plugins can pass `socketPath` or `name` explicitly and use generation 1.

The SDK answers `attn.health` itself.

The connection is full duplex, and attn does not wait its turn. A request from
attn, such as a healthcheck or a `driver.session_closed` for a session whose
process just exited, can arrive while one of the plugin's own requests is still
waiting for its response. The SDK routes by shape: a message carrying a method
goes to its handler, a message carrying only an id resolves the pending request.
Plugin code that talks to the socket directly must do the same.
