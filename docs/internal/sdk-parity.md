# SDK parity

attn drives Claude Code through a port of the contract the TypeScript Agent SDK keeps with the CLI. Parity tests measure the port against the genuine SDK: a scenario says what a caller does, the reference (the SDK at the pin, run by `scripts/sdk-parity/node/driver.mjs`) records what happened on every channel, and `internal/sdkparity` compares another run with that recording. attn has a Rust port, which every build carries, and a Go port, which no build carries; [The ports](#the-ports) says which one each check judges.

| Part | Home |
| --- | --- |
| Vocabulary, recording format, normalizer, diff, manifest, classification | `internal/sdkparity` |
| Scenarios, recordings, attn additions' fixtures, pin, deviations, manifest, classification files | `internal/sdkparity/corpus/` |
| Fetch, tap, orchestrator, record, fixture, compare, manifest, status | `scripts/sdk-parity` |
| Mutants of the Go port and its unreached branches, with their notes | `scripts/sdk-parity/mutate.go`, `corpus/gaps.txt` |
| Reference driver | `scripts/sdk-parity/node/driver.mjs` |
| Rust port's driver | `rust/attn-claude-sdk/examples/port_driver` |
| Options sweep: generators, runner, its stand-in CLI, the reader of the literals `Options` can carry | `scripts/sdk-parity/sweep*.go`, `scripts/sdk-parity/node/sweep.mjs`, `scripts/sdk-parity/node/options-literals.mjs`, `corpus/sweep.jsonl` |
| Transcript functions: runner, their driver, cases | `scripts/sdk-parity/transcripts.go`, `scripts/sdk-parity/node/transcripts.mjs`, `corpus/transcripts/` |
| Declaration reader | `scripts/sdk-parity/node/dts.mjs` |
| Rule probes: generator and declared examples | `internal/sdkparity/probes.go`, `scripts/sdk-parity/node/examples.mjs` |
| Fake model, its script and its request recorder | `internal/fakeclaudeapi` |
| Fake MCP servers a scenario declares | `internal/fakeagent/mcp.go` |
| Stand-ins for `claude`: the player and the scripted CLI | `internal/fakeagent/claude_recorded.go`, `claude_scripted.go` |
| The spec: behaviour statements, each citing the scenario, probe, sweep case or transcript case that shows it, with their measured windows | `docs/internal/sdk-contract/<family>.md`, and `transcripts.md` for the transcript functions |

## The claim and what it leaves out

For every scenario in force, on every CLI a tier runs, the port puts the same argv, environment and stdin lines in front of the CLI as the SDK at the pin, and gives its caller the same yielded messages, callbacks, method results and error kinds. The CLI then reacts the same way on stdout and in the requests it sends the model.

The claim does not cover:

- Order between causal threads. The CLI's own concurrency orders a subagent's frames against the main thread's, control requests against messages, and side requests against the main conversation, so the live tier compares each thread in order and the threads' interleaving not at all.
- Error message text. attn writes its own; only error kinds and their data are compared.
- Timing, except in scenarios tagged `timing`, within a measured window.
- What Anthropic's servers do. Every run except the accounts tier talks to attn's fake API.
- CLI behaviour that only a subscription sign-in shows, such as the 1-hour cache TTL. No scripted run signs in to a subscription (D19).
- CLI behaviour that remote feature flags turn on. Every run except the accounts tier sets `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, which turns the flags off. Every run sets `DISABLE_AUTOUPDATER=1`.
- SDK behaviour that `sdk.d.ts` does not declare and no scenario reaches yet.
- The order of two errors when an exit or an abort ends a query with a claim under way. The reference reports the query's error before `claimed`'s. The port settles `claimed` first, and the replay driver writes the two in the reference's order. Both errors are compared, their order is not. (`lifecycle/spare-claim-open-at-exit`, `lifecycle/spare-claim-open-at-abort`, `lifecycle/spare-claim-settings-refused-at-exit`)
- Known differences that attn does not reach. They are listed on the open "SDK parity drift" seed in attn's garden, each with its evidence, and wait there for the next bump. So 0 `planned` rows in the classification files does not mean that no difference is known.
- Surface the port leaves out (D6): the bridge, browser and extract entry points, the `@alpha` Remote Control host and session store, the settings helpers, internal-only control subtypes, and the functions that list, read, change and fork sessions, such as `listSessions` and `forkSession`.

## Tiers

| Tier | The CLI side | Channels compared | Runs |
| --- | --- | --- | --- |
| Kernel replay | the contract core stepped over a recording; signals, the `stderr` callback, the spawn hook's calls and what a method call returns are the driver's, so both sides leave them out, but for the order in which the calls settle and the error of a call that rejects before the query's error | argv, env, stdin, lifecycle, stderr, yielded, callbacks, calls, errors | CI, `land` |
| Process replay | the player or the scripted CLI, in process and as executables the query driver starts through `os/exec` | as kernel replay, without the spawn hook's calls, whose input is the host's command line and environment, which only a live run shares with the reference, and with what each call returned, in the order the calls were made; in process, on the bubble's clock, also a `timing` scenario's lifecycle delays, each within `sdkparity.TimingSlack` (100 ms) of the recording's | CI, `land` |
| Chat replay | the player under a real harness host, behind attn's chat on a real chat log, run whole and restarted after every line it writes | argv, env against the environment attn gives the chat, stdin with attn's catch-up text in place of the scenario's, lifecycle | CI, `land` |
| Live | the real CLI through the tap, the fake API behind it, once with the reference and once with the Rust port | every channel | `sdk-parity live`, each family flip, each bump |
| Nightly matrix | as live, on the pinned, newest, floor and one rotating CLI | every channel | GitHub, nightly |
| Accounts | the real CLI against Anthropic's API, with a short-lived token | argv, env, stdin, calls, the kinds of yielded messages each thread holds | GitHub, started by hand for each bump and on demand (D19) |

`sdkparity.Tier` selects the channels: `Replay`, `ChatReplay`, `Live` or `Accounts`.

## Channels

A recording is a folder `corpus/recordings/<family>/<name>/`, one file per channel.

| File | Channel | Holds | Compared |
| --- | --- | --- | --- |
| `meta.json` | — | SDK and CLI versions, platform, the scenario's SHA-256, the longest run's duration, the count of identical runs | never |
| `spawn.json` | `argv`, `env` | one entry per CLI process: argv after the executable, the env as `+K=V`, `~K=V` and `-K` against the base environment, the cwd | exact |
| `wire.jsonl` | `stdin`, `stdout`, `lifecycle`, `stderr` | `{seq, t, proc, dir, line}` with `dir` `in`, `out`, `stdin_end`, `signal`, `death`, `exit` or `stderr` (a stderr line as `raw` text); `t` in milliseconds since the process started; `raw` in place of `line` for a line that is not JSON, and `unterminated` on a line with no newline after it | stdin, lifecycle and stderr in order; stdout in order within each causal thread |
| `yielded.jsonl` | `yielded` | each message the caller received | in order; per causal thread in the live tier |
| `callbacks.jsonl` | `callbacks` | each callback's input beside the answer the driver gave, and each `abort` | in order |
| `calls.jsonl` | `calls` | each `Query` method's result, or `threw`, a prewarm entry's claim result as `claimed`, and a claim that throws as `claim` | in order |
| `errors.jsonl` | `errors` | the error that ended the query, startup or a call: its `source` (`options` when `query()` refuses its options before it returns, `query`, `startup`, `prewarm`, `claim`, `claimed` or `call:<method>`), `name`, `instanceOf: "AbortError"` for an instance of the SDK's `AbortError`, `reason` for a `claimed` rejection (the code its message starts with, such as `spare_closed`, which `sdk.d.ts` tells hosts to branch on), and data fields; the driver leaves out the text fields `message`, `telemetryMessage` and `stack` | exact, without the port's `message` (`error-text`) |
| `api.jsonl` | `api` | one summary per request the CLI sent the fake API, with its lane (`answered_by`) | per lane, as a sorted list |

JSON compares by meaning: key order is ignored, array order kept. A causal thread is the main thread, the control frames, each `parent_tool_use_id` or each `task_id`. In the live tier, `sdkparity.CheckYielded` also checks each run on its own: the yielded messages are each CLI process's stdout lines that hold a JSON object or array, minus `control_*`, `keep_alive`, `transcript_mirror` and `sdk_host_only` frames and a final line with no newline, in order, process after process, each number read as the double JavaScript makes of it. A process's frames may stop short, because a caller that ends a query with `close` or `return` is yielded nothing more while the CLI keeps writing.

## Normalization

`sdkparity.Normalize` applies one fixed list. A rule exists only for noise two reference runs of one scenario showed, and it applies only to the channels where they showed it.

| Rule | Channels |
| --- | --- |
| UUIDs, `msg_` and `toolu_` ids, and the values of `request_id`, `task_id`, `parent_task_id`, `waiting_task_ids`, `backgroundTaskId`, `agent_id`, `agentId`, `agentID`, `run_id`, `runId` and the `x-claude-code-agent-id` header become ordinals per kind, by first appearance; the same value under any other key gets the same ordinal | all |
| `written_at`, `timestamp`, `start_time`, `end_time`, `total_cost_usd`, `costUSD`, `fast_mode_state`, `pid`, `durationSeconds`, numbers under keys ending in `_ms` or `Ms`, and the `length` of each entry in a `parts` list (the part's character count, which changes with the digits of a duration in its text) become `<volatile>`; ISO times become `<time>`; the messaging socket path becomes `<sock>` | stdout, yielded, callbacks, calls, errors |
| 64-character hex digests in text become `<hex64>`; the number in a `<…_ms>` tag and the number after `…_ms: ` become `<volatile>`; the date in the CLI's `Today's date is <YYYY-MM-DD>.` becomes `<date>`, so a run on another day compares equal | stdout, stderr, yielded, callbacks, calls, errors, api |
| `__CF_USER_TEXT_ENCODING` leaves the env delta | env |
| `x-claude-code-session-id`, `x-stainless-retry-count`, `x-stainless-runtime-version` and `content-length` headers leave | api |

Stdin, argv, env and the `initialize` request stay exact. When a recording is written, `sdkparity.Portable` replaces the run root with `<root>` and its slug with `<root-slug>`, the CLI's temp folder `/tmp/claude-<uid>` (where it writes task output; the base environment sets no `TMPDIR`) with `<cli-temp>`, loopback ports with `<port>`, and the run's API key or GitHub identity token, and any `sk-ant-` key or token, with `<secret>`; `TestEveryRecordingIsPortable` fails on a recording that still holds `/tmp/claude-<uid>` or `/tmp/attn-sdk-parity`. `sdkparity.MaskRunIDs` then replaces each task and agent id the CLI made up with `<run-id>` wherever a longer string repeats it, such as a tool result or an output file path; a string that is only the id stays for `Normalize` to number.

## Model requests

A recording keeps the CLI's text as the CLI wrote it: the system prompt, tool and command descriptions, messages, and the CLI's own refusals and errors (D18). `sdkparity.SummarizeRequest` keeps each request's whole body and its headers, with `authorization` and `x-api-key` as `<secret>` and the `anthropic-beta` header split into its tokens, so a recording shows which beta changed. The fake API keeps each request in memory and summarizes it after the run, once every `<run-id>` is known.

## Scenario vocabulary

A scenario is `corpus/scenarios/<family>/<name>.json`; its folder is its family. Names of options, methods, hook events and messages are the TypeScript SDK's. `sdkparity.ParseScenario` rejects unknown keys and impossible steps and names the JSON path.

| Key | Holds |
| --- | --- |
| `tags` | `live` (also runs in the accounts tier), `timing` (lifecycle times compared), `slow` (replays in process only, `record` runs its ten runs concurrently, and the matrix runs it beside every other scenario) |
| `changelog` | the changelog entries the scenario shows, such as `0.3.346#9`; each `changelog:` row counts as exercised |
| `files` | files written under the run root before the first query; each path starts with `work/` |
| `queries` | one entry per `query()`, `startup()` or `prewarm()`, run in order |
| `queries[].entry` | `query` (the default), `startup` or `prewarm`; a prewarm entry claims the spare with the query's prompt right after `prewarm()`, or, when a step names the spare, only at each `spare` `claim` step |
| `queries[].aborted` | `true` aborts the query's `abortController` before the driver calls `query()`, `startup()` or `prewarm()` |
| `queries[].startupTimeout` | milliseconds, given to `startup()` or `prewarm()` as `initializeTimeoutMs` |
| `queries[].claim` | a prewarm entry's `ClaimOptions` by TypeScript name; `cwd` is a folder under `work/`, such as `work/sub`, and without it the driver claims for `work/` |
| `queries[].prompt` | `string` (the first step sends it) or `stream` (the steps feed it) |
| `queries[].options` | `Options` by TypeScript name. A string `$session:N` becomes query N's session id, `$mcp:<name>` the `mcpServers` entry of the scenario's MCP server `<name>`, and `$parent:<NAME>` the driver's own variable `NAME`, here and in a `call` step's `args`. `env`, `cwd`, `executable`, `executableArgs` and `spawnClaudeCodeProcess` belong to `spawn` scenarios; the driver sets the executable and the callbacks. An `env` keeps every isolation variable of the base environment (all but `CLAUDE_CODE_ENTRYPOINT` and `USER`) as `$parent:<NAME>`, or the driver stops. `spawnClaudeCodeProcess: true` gives the SDK a hook that records `{command, args, cwd, env keys, signal}` in the callbacks channel and spawns the CLI with them. |
| `queries[].steps` | the steps below, in order |
| `callbacks.canUseTool` | `[{tool, answer, wait}]`, each answering one call, first match first |
| `callbacks.hooks` | `{<HookEvent>: [{matcher, timeout, onFailure, answer, wait}]}`, each a matcher group answering every call |
| `callbacks.onElicitation`, `callbacks.onUserDialog` | `[{answer, wait}]`, answering the calls in order |
| `callbacks.stderr` | `true` sets `Options.stderr`, which records each chunk it gets |
| `model` | the fake model's rules, below |
| `mcp` | `{<name>: {transport, createSdkMcpServer, headers, wait, tools, resources}}`: fake MCP servers, `stdio`, `http`, `sse` or `sdk`, `createSdkMcpServer: true` on an `sdk` server to build it with the SDK's `createSdkMcpServer` and `tool()`, `headers` the request headers an `http` server's config names, `wait` `{<method>: <label>}` on an `sdk` server the driver builds, which then holds its answer to each message of that JSON-RPC method until a `resolve` step names the label, each tool `{name, description, inputSchema, result, throw, elicit}` with `result` the `CallToolResult` every call returns, `throw` the message of the error a `createSdkMcpServer` tool's handler throws in place of a result, and `elicit` the `elicitation/create` params a `stdio` tool sends before it answers, each resource `{uri, name, mimeType, text}`; every server is given to a query as `$mcp:<name>` |
| `cli` | a script the scripted CLI runs in place of `claude`, in every tier; a scenario has a `model` or a `cli`, not both |
| `parentEnv` | variables the driver's own environment carries on top of the base, as a host started inside a Claude Code session would, or a variable the SDK reads from its own process, such as `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`. It may replace `CLAUDE_CODE_ENTRYPOINT` and `USER`, never an isolation variable. Each spawn's env delta is against this parent environment. |

An `answer` is the JSON the callback returns: `null` to return `null`, `{"undefined": true}` to return `undefined`, `{"throw": "<message>"}` to throw, and the string `$input` anywhere in it stands for the tool's input. With `wait`, the callback holds its answer until a `resolve` step names the label.

| Step | Does |
| --- | --- |
| `{"send": "text"}` or `{"send": {text or content, priority, uuid, shouldQuery, …}}` | writes a user message to the prompt stream |
| `{"send": {"item": {…}}}` | yields the item to the prompt stream as it is, whatever its `type` |
| `{"await": "<event>"}` | waits for the next `result`, `message:<type>[/<subtype>]`, `callback:<name>`, `abort:<name>`, `end`, `error`, `call:<handle>`, `mcp:<server>/<method>`, a JSON-RPC message the scenario's `sdk` server `<server>` has handled, once any answer it gives is handed to the SDK, or, in a prewarm entry, `spare:exited`, the spare's `exited` settling; the n-th await of an event waits for its n-th occurrence. `mcp:` names a server the driver builds itself, not with `createSdkMcpServer` |
| `{"call": "<method>", "args": […], "as": "<handle>"}` | calls a `Query` method; without `as` the step waits for its result. A string `$task:N` in `args` becomes the `task_id` of the N-th `system/task_started` message the query yielded, and `$throws` an iterable whose first read throws |
| `{"resolve": "<label>"}` | releases the oldest callback or MCP server answer waiting on the label |
| `{"release": "<hold>"}` | releases a model hold with `POST /control {"release": "<hold>"}` |
| `{"pause": true}`, `{"resume": true}` | stop and restart reading the message stream; callbacks keep running |
| `{"end": "input" \| "throw" \| "close" \| "abort" \| "return"}` | ends the input stream, makes it throw, calls `close()`, aborts the controller, or breaks the message loop |
| `{"spare": "claim" \| "close"}` | in a prewarm entry, calls the spare's `claim()` with the query's prompt and claim options, or its `close()`; a step that reads the query, such as a `call`, an `end` or an await on a message, comes after a claim step |
| `{"kill": "SIGTERM" \| "SIGKILL"}` | sends the signal to the CLI process the tap started last, as another program would; a stand-in plays its recorded end itself |

Every step waits only on what a caller can see. A stream prompt has one `end` step, and after it a query only awaits and calls methods.

### Model rules

`model` is a list of rules, `{when: {prompt}, times, reply}`. The fake API answers each conversation request, the main thread's or a subagent's, with the first rule whose `when.prompt` is in the text since the last reply and that has uses left. `times` caps a rule's uses; without it, the rule answers every match. Matching never depends on request order, because the CLI sends side requests concurrently. Side requests (titles, suggestions, goal checks) and requests no rule matches get the fake API's default replies, such as `Noted.`. A request that offers no tools counts as a side request, so no rule answers a query run with `tools: []`. A subagent's first request carries the `prompt` of its `Agent` call, so a rule on that phrase answers the subagent.

| `reply` key | Holds |
| --- | --- |
| `thinking` | a thinking block, first, signed with `fakeclaudeapi.ThinkingSignature` |
| `text` | a text block, after the thinking |
| `tool_use` | `[{name, input}]`: a `tool_use` block for each call, any tool, after the text |
| `stop_reason` | `end_turn`, `max_tokens`, `stop_sequence`, `tool_use`, `pause_turn` or `refusal`; the default is `tool_use` when the reply calls a tool and `end_turn` otherwise |
| `context_tokens` | the cached context, in tokens, the reply's usage reports in place of the model's; above the 40,000-token cached prefix every reported context holds |
| `error` | `{status, headers, body}`: the HTTP error the fake API answers with, alone in its reply |
| `hold` | `{name, after}`: the stream stops after the event `after` names until a `release` step names the hold. The events are `message_start`, `message_delta`, and `content_block_start`, `content_block_delta` and `content_block_stop` followed by `:<block index>` |

Every reply gets a fresh message id and fresh `tool_use` ids. `fakeclaudeapi.ScenarioScript` checks the rules and that each `release` step names a declared hold.

Release a hold only after an `await` on a message the held stream already sent. A hold is not neutral: the CLI can resend a request it waited on, so only the ten identical runs prove a held scenario stable. A hold also orders a background task against the main thread. For example, `background/bash-in-background` holds the main thread's reply until the step that awaits `task_notification`.

The CLI asks for and runs a tool as soon as the tool's block stops, while the rest of the reply still streams. The fake API writes a reply with no hold in one piece, so the tool's block and the reply's `message_delta` reach the CLI together, whatever the load: net/http sends nothing of a body under 3,948 bytes before the handler returns. `TestEveryUnheldReplyReachesTheCLIInOneWrite` fails a scenario whose unheld reply streams more; the longest streams 1,529 bytes (`background/foreground-agent-kills-its-bash`). A reply that calls a tool and must have its permission request and tool result before `message_delta` holds after `content_block_stop:<last index>`, and the scenario releases it after `await message:user`, the tool result. A background command that must finish at a set point runs `curl` against `$ANTHROPIC_BASE_URL/v1/messages` with a `tools` list and a prompt a held rule matches, so a `release` step ends it (`attn-chat/two-runs-one-batch`).

On CLI 2.1.353 with an API key, the CLI retries a 401 ten times with backoff, about three minutes, unless the reply carries `x-should-retry: false`. A 429 carrying the `anthropic-ratelimit-unified-*` headers yields `api_retry` and no `rate_limit_event`. An `Agent` call starts its subagent in the background. In auto mode a call auto mode allows without its safety check, such as `touch` in the working folder, runs (`permissions/mode-auto`). The check itself runs on the server, which the fake API does not pass through, so the CLI writes `informational` `auto_mode_no_server_check` and refuses each call the check must judge with `permission_denied` `auto_mode_no_check_in_session` and no `can_use_tool` (probe BUG-660e5f8 on seed s-wamere).

The orchestrator starts a scenario's `http` and `sse` MCP servers before the CLI spawns, so the first request's tool list does not depend on a connection race. For a `stdio` server it links `scripts/sdk-parity` as `fake-mcp` for the CLI to spawn. All three serve `initialize`, `tools/list`, `tools/call`, `resources/list` and `resources/read` from `internal/fakeagent/mcp.go`. After an accepted url-mode elicitation, the `stdio` server sends `notifications/elicitation/complete`. The driver builds an `sdk` server itself, as an object with `connect(transport)` that answers the same methods. With `createSdkMcpServer: true` it calls `createSdkMcpServer` and `tool()` instead, with each tool's `inputSchema` as a zod shape: an object whose properties are each a string, number or boolean, optional unless `required` names it.

### CLI scripts

A `cli` script is a list of steps, each with one action. After the last step the scripted CLI reads stdin to its end and exits 0.

| Step | Does |
| --- | --- |
| `{"expect": "<type>[/<subtype>]"}` | reads one stdin line; a line of another kind, or stdin ending first, ends the CLI with exit 1. A kind without a subtype matches every subtype. The subtype of a control request or response is its `request.subtype` or `response.subtype` |
| `{"expect": "stdin_end"}` | waits for stdin to end; a line first ends the CLI with exit 1. Nothing reads stdin after it |
| `{"sleep": <ms>}` | waits that many milliseconds, on the bubble's clock in process, keeping what stdin and signals bring meanwhile for the steps after it |
| `{"answer": <control_response>}` | writes the frame as the answer to the last control request read, with that request's `request_id` |
| `{"emit": <frame>}`, `{"emit_raw": "text"}` | writes a frame, or a line as given; the process log records a line that is JSON as a frame, as the tap does. `emit_raw` also takes a list of parts joined into one line: a string, `{"hex": "<bytes>"}` for bytes JSON text cannot hold, or `{"repeat": "<text>", "times": <n>}` for a line too long to commit. With `"unterminated": true` the line gets no newline, and nothing writes to stdout after it |
| `{"ask": <control_request>}` | writes a request to the SDK; a later `expect` of a `control_response` reads its answer, and an answer to no open ask ends the CLI with exit 1 |
| `{"cancel": true}` | writes a `control_cancel_request` for the last ask |
| `{"ignore_eof": true}`, `{"ignore_sigterm": true}` | keeps running after stdin ends, or after SIGTERM, until SIGKILL |
| `{"stderr": "text"}`, `{"exit": 0}` | writes a line to stderr, recorded as a `stderr` event, or exits with the code. The CLI exits as it writes the step before an `exit`, so a stdin end or signal reaching it after that write, such as one a caller sends in answer, is not recorded. A stdin line still is, so a caller that writes one there fails the replay |

`TestScriptedFramesHaveARealExample` fails on a frame a script writes whose kind, or one of whose key paths, no recording of the real CLI shows. A frame the real CLI never sent here cites its `sdk.d.ts` declaration row with `"declared": "<row>"` on the same step.

## Stand-ins

Two stand-ins take the place of `claude`, in process for the port's tests (`fakeagent.PlayClaude`, `fakeagent.ScriptClaude`, each a `sdkparity.Starter` started inside a `synctest` bubble) and as the `claude` executable through `fakeagent.Main`, which reads `claude_stream` in `fakeagent.json`:

- The player plays a recording back by the positional rule its doc comment states. In process it lets the bubble settle before each run of output lines, so a caller that wrote a stdin line before reading what the reference read first gets exit 1. It settles by sleeping a nanosecond on the bubble's clock, since Go refuses a second `synctest.Wait` beside the caller's, so each run starts a nanosecond of bubble time late: a caller's `synctest.Wait` returns before the run's first line is written, and the caller sees it once it reads stdout or calls `time.Sleep` past that nanosecond before `synctest.Wait`. Each later line of the run comes at its recorded gap after the one before, on the bubble's clock, so the caller handles a line before the next arrives wherever the reference had time to. It plays a `timing` scenario at the recorded offsets, and writes each recorded stderr line in its place. Each line a stand-in writes about itself starts `fake claude: `; `replay-ts` prints those.
- The scripted CLI runs a scenario's `cli` script.

As executables both write their own process log, as the tap does for the real CLI. A stand-in killed with SIGKILL cannot record its death, so it starts itself again as `claude-exit-observer`, which appends `death` to `wire.jsonl` when the stand-in ends without recording an exit.

## The options sweep

`corpus/sweep.jsonl` holds what the reference does with every `Options` value, alone and beside each other field, up to the first user line. `scripts/sdk-parity/sweep_generators.go` holds one generator per `member:Options.<field>` row: its values, adversarial ones among them (a leading `-`, commas, `=`, empty strings, non-ASCII, mixed-case env keys), the channels its values reach alone (`argv`, `env`, `initialize`, `user`, `cwd`), and for a delivery field the field it delivers. A value is `Options` JSON with markers `sweep.mjs` turns into what only code makes: `$fn:<name>` for a callback, an abort controller, a session store, an in-process MCP server's instance or the spawn hook, `$claude` and `$missing` for an executable that is there and one that is not, and `$parent:<NAME>`.

The cases are a baseline with no options, one case per value, then one per pair of fields that reach anything but the cwd or choose how another field gets there. A pair takes each field's accepted values in turn. A delivery field takes each of its values, and every combination with the field it delivers. Each case calls `query()` with the string prompt `sweep` against `claude-sweep`, which is the `scripts/sdk-parity` binary under that name. It logs how it was started and each stdin line through the first user line. It answers initialize with the pinned CLI's version, capability fields and confirmations, and answers the user line with a result. A line is `{case, options, spawns: [{argv, env, cwd}], stdin, error}`, made portable and normalized as a recording is.

`sweep` fails before it runs when a `member:Options` row has no generator or a generator has no row, or when a string literal an `Options` value can carry appears in no case at one of its paths. `scripts/sdk-parity/node/options-literals.mjs` walks the property types of `Options` with the pinned compiler, without passing through a function type, and prints each path with its literals: a `Settings` literal has one path under `settings` and one under `managedSettings`, and a member of a union whose objects differ by a literal member, as `thinking` by `type`, has a path per object. After its runs it fails in three cases. The forward and the reversed run, each its own node process, differ on any case. A value marked refused is accepted alone, or an accepted one is refused alone. A field's values alone change other channels than its generator names. On SDK 0.3.353 it runs 2347 cases: 72 fields and 1891 pairs.

## Transcript functions

Some SDK functions read transcripts without Claude Code: `copyTranscriptForFork`, `copySubagentsForFork` and `readUsageStats`, which `internal/claudesdk/transcripts` ports. No scenario can show them, so each has cases: `corpus/transcripts/<function>/<name>.json` holds a made-up transcript, the options, and in `want` what the reference made of them. Never put a real transcript in a case.

| Key | Holds |
| --- | --- |
| `call`, `options` | the function and its options as JSON; `<root>` in them is the case's own folder |
| `source` | the stream `copyTranscriptForFork` reads |
| `files`, `times` | files under `<root>`, and when each file, link or folder was written; a file without a time has 2026-01-01, and a link 2025-01-01 |
| `links`, `modes` | symbolic links and what each points to, and the permissions of files and folders in octal; the replay test skips a case with `modes` when it runs as root |
| `now`, `timeZone` | the clock and the zone `readUsageStats` counts its days by; without a zone, UTC |
| `refuse`, `lose` | the files `createFile` fails for with `EACCES`, and those it says it wrote and did not |
| `want` | the result, the error, the output's bytes, the files created with their folder, bytes and time (a link's own), the folders the call made with their permissions, and the warnings |

A transcript is a list of lines: a JSON object for its compact text, a string for any other line, and `{"$text": …}` or `{"$bytes": "<base64>"}` for bytes that end without a newline or are not UTF-8.

`sdk-parity transcripts` runs every case, or the files named, through the reference and the Go port, writes the reference's answers into the cases, and fails when the port's differ. With `ATTN_CLAUDESDK_TRANSCRIPTS` naming a build of the Rust port's example `transcript_call`, it judges the Rust port. The reference runs the cases in one node process, but each `readUsageStats` case in its own, with `<root>` as the config folder. `TestEveryTranscriptCaseReplays` runs the port over the committed cases. Results compare by meaning, and bytes, files and warnings exactly. An error compares only as one, since its text is the port's own. The reference also gives a subagent's copy its source's access time, where the port sets the time of the copy. No case can show it, because reading a file changes it.

## The manifest

`corpus/manifest.json` lists every row of the pinned SDK's contract, sorted by id: `{id, kind, hash, doc}`. `hash` covers the row's declaration with comments and whitespace removed; `doc` covers its doc comment, so a bump tells a doc-only change, which moves `doc` alone, from a change to the declaration. It holds ids and hashes, never declaration or CHANGELOG text. An id holds no whitespace, so a classification line can name it: `dts.mjs` writes a space or `%` in a name or literal as its URL escape (`enum:ApiKeySource=/login%20managed%20key`). `scripts/sdk-parity manifest` builds it from four sources and none of them is the bundle:

| Source | Rows |
| --- | --- |
| `sdk.d.ts`, read by `dts.mjs` with the pinned TypeScript compiler | `export:<name>`, `decl:<name>` for a declaration that is not exported, `member:<Type>.<name>` (a member of an inline type adds its path: `member:Options.systemPrompt.preset`), `enum:<Type or member>=<literal>` for a union of string literals, `message:<Type>` for each `SDKMessage` member, `wire.control_request:<subtype>` for each `SDKControlRequestInner` member, `wire.stdout:<type>[/<subtype>]` for each `StdoutMessage` member |
| The other type entry points | the same rows prefixed with the entry, as `./bridge:export:<name>` |
| `package.json` and `manifest.json` | `entry:<export path>`, `meta:claudeCodeVersion`, `meta:sdkCompat.harnessSchema` |
| The CHANGELOG clone | `changelog:<version>#<n>` for each entry of each release after the one paired with `pin.json` `floor`, up to the SDK built; with no floor, the SDK's own release. An older entry a scenario's `changelog` names stays, because that scenario still shows it at the pin. |
| The committed recordings | `capture.argv:<flag form>` (`--flag=` for a joined value, `--flag+` for a value in the next argument, `--flag` for a switch), `capture.env:<NAME>` for each key the reference adds, changes or removes, `capture.control_request:<subtype>` and `capture.control_inbound:<subtype>` for subtypes `sdk.d.ts` does not declare, `capture.stdout:<kind>` for kinds it does not declare, `capture.filtered:<kind>` for a kind some CLI wrote and no recording yielded |

A recording exercises the capture rows it shows, the `wire.*` rows of the subtypes and kinds on its pipes, `enum:HookEvent=<event>` for each `hook_callback` and registered hook, and its scenario's `Options` keys, `Query` calls and `changelog` entries, plus `createSdkMcpServer`, `tool` and the members of their options a `createSdkMcpServer` server uses; every recording exercises `pathToClaudeCodeExecutable`, which the driver sets on every query. After `record` adds or changes a recording, rerun `manifest` at the pin: `TestManifestHoldsWhatTheRecordingsExercise` fails while the capture rows differ from what the recordings show or a recording exercises a row the manifest lacks.

## Classification

Every manifest row is classified in `corpus/classification/<family>.txt` as `<row or glob> <status> <Go identifier | reason>`:

| Status | Means |
| --- | --- |
| `planned [note]` | the family's port child will port it |
| `ported <identifier>` | the port implements it as the named Go identifier |
| `passthrough <reason>` | the port carries the value raw |
| `not-ported <reason>` | a decision not to port it |
| `not-applicable <reason>` | not part of the CLI contract |

`*` in a glob matches any run of characters. An exact line beats every glob, and a `ported` line is always exact. `TestEveryManifestRowIsClassified` fails when a row id holds whitespace, a row has no line or two (two exact lines, or two globs and no exact line), when a line names a row the manifest lacks or a glob matches none, when a status is unknown, a reason or identifier is missing, or a file is not named for a family. Exact lines name the API surface, so a new `Options` field, `Query` method, control subtype, stdout kind or capture is unclassified until someone decides; globs carry members of types the port passes raw, so a new member of one follows its type.

A scenario is in force when every row its recording exercises is `ported`, `passthrough` or `not-applicable`, and no `scenario:<family>/<name> planned <note>` line in its family's file leaves it planned. Only scenarios in force run against the port. The corpus stage adds a scenario line when it records behaviour the port does not match yet, so the scenario stays out of every tier without taking the rows other scenarios hold in force; the port's fix deletes the line. `TestEveryManifestRowIsClassified` fails on a scenario line that names no recorded scenario of its family.

## Rule probes

A rule probe is a scenario named `probe-<row>.json` that `go run ./scripts/sdk-parity probes` writes from the manifest, so a row a bump adds gets its probe without anyone writing one. Each frame or request it writes for a row is the smallest value the row's `sdk.d.ts` declaration admits, which `examples.mjs` reads with the pinned TypeScript compiler, and cites the row with `declared`; a capture row gets a frame of its kind alone. Every probe runs the scripted CLI with a `canUseTool` callback and, except where the table says otherwise, under a string prompt, so the SDK ends stdin where its run ends, with a turn that starts with `session_state_changed` `running`, as the CLI does.

| Probe | Rows | Family | The CLI |
| --- | --- | --- | --- |
| run end | each `wire.stdout` and `capture.stdout` row, and each `enum:SDKSessionStateChangedMessage.state` literal | `frames` | writes `result`, the frame, a permission ask, `idle` and a second ask. Stdin ending before the first answer shows the frame ended the run; before the second, that the run kept its `result`; both answered, that the frame opened a new run |
| answer | each `wire.control_request` and `capture.control_inbound` row | the family whose classification line holds the row | asks the subtype, asks permission, reads one answer and ends the run; an answer written before stdin ends is recorded, and an ask still open then is silent |
| by hand | `probe-run-end-without-running`, `probe-run-end-self-started-turn`, `probe-run-end-error-result-exit` | `frames` | writes no `running` before its `result`; under a stream prompt, starts a turn after the run ended; exits after an error `result` with no `idle` |
| JSON | `probe-json-<case>` | `frames` | writes one line with `emit_raw`: text that is not JSON, JSON that is not an object, numbers, keys and strings a decoder may read differently, invalid UTF-8, or a line over 16 MiB |

Where stdin ends before an answer a probe expects, the scripted CLI exits 1; that exit is the observation. `TestEveryRuleProbeIsGenerated` fails while the committed probes differ from the ones the manifest calls for.

A probe pins a rule, not a row: an answer probe has the CLI ask for subtypes only the SDK sends, and a run-end probe writes the smallest frame of each kind. So no row counts as exercised by a probe, in `status` or in any check that a row is exercised; each row still needs a scenario written for it. A probe is in force by the rows its recording exercises, as any scenario is.

## Deviations

A deviation is a place where the port differs from the reference on purpose. `corpus/deviations.txt` holds one per line: `<name> <scenario glob> <channel> <what differs> <recording | -> <reason>`. The glob is a `path.Match` pattern over the scenario's `<family>/<name>`, so `*` stops at `/` and `*/*` names every scenario. `what differs` names one of the mechanisms in `sdkparity`, and `Diff` applies it only to the scenarios the glob matches, on that channel, to each CLI process on its own.

| Name | Channel | What differs |
| --- | --- | --- |
| `double-sigterm` | lifecycle | the reference's abort sends SIGTERM twice, an artifact of Node's spawn `signal`; the port sends it once |
| `error-text` | errors | error message text is attn's own: the reference records no `message`, `telemetryMessage` or `stack`, and `Diff` drops the port's `message` |
| `group-kill` | lifecycle | attn kills the CLI's process group after the CLI exits (D13) |

## The ports

`rust/attn-claude-sdk` is the port every build of attn carries. Its example `port_driver` drives it through a scenario as `driver.mjs` drives the SDK, and writes the same four channels. `live`, `matrix`, `floor` and `bump` build that example with cargo before their first run; `accounts` takes a finished build through `--port-driver`. `internal/claudesdk` is the Go port, which only tests and generators use.

| Check | Judges |
| --- | --- |
| `live`, `matrix`, `floor`, `accounts`, and the live and floor checks of `bump --verify` | the Rust port |
| `make test-rust-claude-sdk` in CI: the kernel and out-of-process replays, the sweep and the transcript cases | the Rust port |
| The replay tiers and the sweep in `go test`, where `prove` and `bump --verify` take their tests from | the Go port |
| `mutate` | the Go port |
| `transcripts` | the Go port, or the Rust one when `ATTN_CLAUDESDK_TRANSCRIPTS` names its example |
| `replay-ts`, `sweep`, and the matrix's player fidelity and drift steps | no port, only the reference |

The Go port is the contract core (`Prepare`, `Begin`, `Step`, `DecodeState`), which does no I/O, reads no clock and draws no random number, and `query`, which runs the core over a CLI process. `internal/sdkparity/portdriver` drives it through a scenario as `driver.mjs` drives the SDK and returns the same four channels. Its yielded lines hold each message as `JSON.parse` reads it, so a number above 2^53 compares as the double the reference saw; `Message.Raw` keeps the CLI's bytes. In process it hands the port the stand-in's first output after each line the port wrote only once the bubble settled, as the reference's CLI takes real time to answer, so what the port does meanwhile without the CLI comes first. Each driver hands consecutive `send` steps over together, since `driver.mjs` queues them in one turn of its event loop, and the port takes messages that are ready together with no line of the CLI between them, as the SDK does (`turns/control-item-in-prompt-stream`). A `send` after an `await` comes on its own (`turns/control-item-in-prompt-stream-stubborn-cli`).

`internal/claudesdk/families.txt` gives each of the Go port's files one family. The dispatch tables live in shared files: `argvTable` and `envTable` in `launch.go`, `initializeTable` in `initialize.go`, and `stdoutTable`, `inboundTable`, `outboundTable` and `methodTable` in `step.go`. Each holds one row per manifest row, and the row names a stub in its family's file. A family ports a row by filling in its stub and changing the row's classification line to `ported`; it edits no shared file. A family's `Query` method calls `Query.Call` with its TypeScript name (`query/call.go`), which runs the method's `methodTable` row and waits for the `Resolve` that answers it.

| Test | Fails when |
| --- | --- |
| `TestPortContractMatchesCorpus` | a dispatch table lacks a manifest row of its kind, holds a row that is not one, or files a row under another family than its classification |
| `TestEveryFileHasOneFamily` | a port file is missing from `families.txt`, listed twice, or listed under a name that is not a family |
| `TestCoreImportsNoIO` | the core imports a package or calls a function that does I/O, reads the clock or draws a random number, or starts a goroutine |
| `TestEveryPortedRowNamesAGoIdentifier` | a `ported` line names an identifier the port does not declare |
| `TestEveryPortedWireRowIsExercised` | no scenario in force exercises a `ported` row a recording can show |
| `TestEveryRecordedLineRoundTrips` | a recorded stdout line in valid UTF-8 reaches the caller changed |
| `TestSweepCasesSpawnLikeTheSDK` | a sweep case whose options are all ported spawns, writes stdin or refuses differently from the reference |
| rapid properties in `properties_test.go` | the zero `State` answers an event with anything but `Refused`, `initialize` is not the first line, a request id repeats, runs do not open and end in turn, an effect follows `Ended`, or a state decoded from its encoding steps differently |

## attn additions

Go-only API the TypeScript SDK does not have:

| Addition | Why |
| --- | --- |
| `Settings` on the port's `Query` | sends `get_settings`, which `sdk.d.ts` declares but no public method sends, for model discovery (F18); its fixture is `control/get-settings` |
| `Call` on the port's `Query` | runs a `Query` method by its TypeScript name, so every typed method sends its request and waits for its answer the same way |

An addition's contract is the pinned CLI's answer, kept as a fixture because no reference recording can show it. `corpus/fixtures/<family>/<name>.json` names a base recording and the control requests to send; `fixture` starts the CLI with the base's argv and environment, writes the base's `initialize` line and then each request once the one before it is answered, and writes the recording to `corpus/fixtures/<family>/<name>/`. `status` counts the rows a fixture exercises, and `TestEveryFixtureIsRecorded` fails when a fixture file changed after its recording.

## Commands

Run from the repository root:

- `go run ./scripts/sdk-parity fetch [version]` downloads an SDK release, its platform CLI, the TypeScript compiler and zod (a peer dependency of the SDK) at the versions in `scripts/sdk-parity/node/typescript.version` and `zod.version`, and a clone of anthropics/claude-agent-sdk-typescript into `~/.cache/attn-sdk-parity/`. Each tarball must match its npm `dist.integrity`; nothing runs `npm install` or a package script.
- `go run ./scripts/sdk-parity record [--out dir] [--entrypoint attn|sdk-ts] [family/name …]` runs the reference ten times on the pinned CLI, or on the scripted CLI for a scenario with a `cli` script, and writes the recording only when every run matches the first and no run tried to reach a host. For a `slow` scenario, `record` starts all ten runs concurrently. For other scenarios, `record` runs them serially. `--out` writes the recordings under another folder; `--entrypoint sdk-ts` leaves `CLAUDE_CODE_ENTRYPOINT` out of the base environment, so the SDK sets its default, to show what attn's entrypoint changes. A SIGTERM repeated 0.1 ms later counts once in that match, because the kernel and Go's runtime merge a signal that arrives while the same signal is pending.
- `go run ./scripts/sdk-parity replay-ts [family/name …]` runs the reference against each committed recording through the player executable and fails when any channel the replay tier compares, or stdout, differs from the recording. The api channel is left out, because the player sends the fake API nothing. A failure means the replay tiers no longer test what the reference does.
- `go run ./scripts/sdk-parity timings [--runs N] [--env K=V] <family/name | path.json>` runs the reference N times, 20 by default, and prints each lifecycle event's delay after the event before it, run by run, with the window: the spread doubled, from the fastest run minus half the spread to the slowest plus half. `--env` adds a variable to the base environment, which the driver and the CLI both get.
- `go run ./scripts/sdk-parity fixture <family/name> …` records an attn addition's fixture: ten runs of the pinned CLI through the tap, written only when every run matches the first and no run tried to reach a host.
- `go run ./scripts/sdk-parity account-answers` sends the pinned CLI an `initialize` with a claude.ai sign-in and with an empty `HOME`, and writes the `account` each answers to `internal/fakeagent/journals/claude.accounts.json`. The claude.ai sign-in is made up: the files `claude auth login` writes, holding a token that is not one and an invented email, organization and plan. The CLI answers from those files without a network, so the command uses no account. It records nothing when the answer lacks those details or the CLI tries to reach a host. It cannot show a field that a real login's files would add. The stand-in claude answers only these accounts, and `TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered` fails until they are recorded on the pinned CLI, so run it with each pin bump, on Linux, where the CLI reads the sign-in from a file.
- `go run ./scripts/sdk-parity sweep` runs the options sweep forward and reversed, and writes `corpus/sweep.jsonl` only when every check passes. Its tripwire is 10 minutes per order.
- `go run ./scripts/sdk-parity transcripts [case.json …]` records [the transcript cases](#transcript-functions) and compares the Go port with them.
- `go run ./scripts/sdk-parity live [--family f] [--cli path] [family/name …]` runs each scenario in force, or those named, with the reference and with the Rust port on the pinned CLI, or on the scripted CLI for a scenario with a `cli` script, and fails when any live channel differs or either run tried to reach a host. `--cli` runs another claude in place of the pinned one.
- `go run ./scripts/sdk-parity accounts --port-driver path [--out dir] [family/name …]` runs [the accounts tier](#the-accounts-tier) over every scenario tagged `live`, or those named, and writes `accounts.txt` and each run's recording under `--out`. It runs only in its GitHub job, the only place that can get the token it needs. When a run fails, its driver log is there too, and a run the tap stopped keeps its recording.
- `go run ./scripts/sdk-parity prove [--out dir] [family]` runs the Go port's and the harness's tests, and `live` on the pinned CLI and on the `claude` on `PATH`, prints each family's planned rows, and writes all of it to `prove-<family>.txt` (`prove-all.txt` without a family). It fails when no `claude` is on `PATH`. Named a family, it also lists that family's planned rows and recorded scenarios not in force, and fails while there are any.
- `go run ./scripts/sdk-parity compare [--tier replay|chat-replay|live|accounts] <want> <got>` prints each difference between two recordings.
- `go run ./scripts/sdk-parity manifest <version>` fetches that release if needed, writes `corpus/manifest.json` and prints the rows added, removed and changed since the committed one.
- `go run ./scripts/sdk-parity probes [--manifest path] [--out dir]` writes the rule probes the manifest calls for into the scenario folders, deletes the ones it no longer calls for with their recordings, and prints both. Run it after `manifest`, then `record` the probes it names and run `manifest` again.
- `go run ./scripts/sdk-parity status [--family f] [--rows]` prints each family's rows by status, its planned rows no fixture and no recording but a probe's exercises, and its scenarios and how many are in force; `--rows` lists each row. It exits non-zero on any gap `TestEveryManifestRowIsClassified` reports and on a row a recording or fixture exercises that the manifest lacks.
- `go run ./scripts/sdk-parity matrix [--out dir]` runs [the nightly matrix](#the-nightly-matrix) and writes `matrix.txt` and `drift.txt` under `--out`. On Linux it needs a user namespace that keeps its capabilities; on Ubuntu, `sysctl kernel.apparmor_restrict_unprivileged_userns=0`.
- `go run ./scripts/sdk-parity mutate [--out dir]` runs [the mutants and the branch report](#mutants-and-unreached-branches) and writes `mutate.txt` and the cover profile `cover.out` under `--out`.
- `go run ./scripts/sdk-parity floor --probe` fetches each paired release below the pin, newest first, and checks its CLI as the matrix checks the newest one: the Rust port against the reference in every scenario in force, and the reference in every recording of the real CLI with no [break](#the-nightly-matrix) its recording lacks. It stops at the first CLI that fails, prints a row per CLI, and writes the oldest that passed to `pin.json`'s `floor`. Move `claudesdk.Floor` and the Rust port's `FLOOR` with it, rerun `manifest` at the pin, and delete the classification lines `TestEveryManifestRowIsClassified` names.
- `go run ./scripts/sdk-parity bump <version>` moves `pin.json` and the pinned release in both ports (`claudesdk.Pinned` and the Rust port's `PINNED`) to that release and records every scenario and fixture at it. It keeps a committed recording only when its `meta.json` (`scenario`, `scenario_sha256`, `sdk`, `cli`) and normalized channels are unchanged (such as a rerun at the same pin), so raw ids and times stay as committed. Otherwise it rewrites the recording and prints the changed channels, plus each `identity:` difference: an env difference left once the old SDK version reads as the new one, which means the SDK's identity rules changed. It then runs `manifest`, `sweep` and `transcripts`, and checks classification. It stops when a recording, `sweep` or `transcripts` fails, or when classification reports a problem. Otherwise it runs the checks of `bump --verify`.
- `go run ./scripts/sdk-parity bump --verify` checks classification, runs `probes`, records any scenario whose recording is missing or whose scenario file changed (such as a new or updated probe), and reruns `manifest` when new recordings were written. It then runs the checks a bump lands on, at the current pin: the tests that read the corpus (`internal/claudesdk`, `internal/sdkparity`, `internal/fakeagent`, `internal/harness/internal/claude`, `internal/harness/internal/streamjson`, `scripts/sdk-parity`, and in `cmd/attnd` only `TestVisionCheckAnswersAsTheHeadlessRecordingShows`), `live` on the pinned CLI, the floor, and `oldest-sdk` on the pinned CLI. It leaves out [the accounts tier](#the-accounts-tier), which a bump runs on GitHub. The floor check runs the floor CLI as `floor --probe` runs each CLI. When the floor fails, it walks up the paired releases to the oldest that passes and writes it to `pin.json` and to both ports.
- `go run ./scripts/sdk-parity guard` prints `sdk <newest SDK on npm> cli <version> <path>`, the Claude Code that `claude_chat_executable` resolves to, in the daemon's order: the setting, `ATTN_CLAUDE_CHAT_EXECUTABLE`, or the chat adapter's default on `PATH`. It prints `cli unknown: <reason>` when that executable does not run.
- `go run ./scripts/sdk-parity oldest-sdk [--cli path]` asks the pinned CLI, or the one `--cli` names, for `get_binary_version` and prints its `oldestDesktopSdk`, the oldest SDK it serves. It fails when the pin is below it. The SDK never sends `get_binary_version`, so the command sends it as a fixture does, against the fake API.
- `go run ./scripts/fakeclaudeapi serve -script <rules.json>` serves the fake API with a scenario's `model` rules, for trying them by hand against a CLI.

Each run gets its own root under the system temp folder (`/tmp/attn-sdk-parity/runs/` on Linux), never under `HOME`, because the CLI reads every `.claude` folder above its cwd. The root holds a scratch `HOME` with the CLI's config, `work/` as the cwd, and the logs. The node driver and the CLI get a fixed base environment: `PATH`, the scratch `HOME`, `USER=sdk-parity`, both config folders, the fake API's URL and key, `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, `DISABLE_AUTOUPDATER=1`, `CLAUDE_CODE_ENTRYPOINT=attn` (attn's identity, D5, so the env channel compares it exactly), and proxy variables that point at a proxy refusing every host. `attn-chat` runs add the variables attn gives every chat agent (`launchenv.Agent`), with fixed values: `ATTN_INSIDE_APP=1`, `ATTN_AGENT=claude`, `ATTN_TERMINAL_ID=chat/sdk-parity` and `ATTN_AGENT_CREDENTIAL=sdk-parity-credential`, the credential the `attn` MCP server's `Authorization` header expands. The node driver exits once the SDK holds no timer and no child, so a close's SIGKILL lands inside the run. A run fails when `refused-hosts.log` is not empty, when it passes its tripwire (ten times the recorded duration and at least 30 seconds, 15 minutes for a first recording), or when a process group it recorded at spawn outlives it.

## The release automation

The "Claude Agent SDK parity" automation moves the pin once a week and whenever the user starts it (D17), as `.agents/skills/sdk-parity-sync/SKILL.md` says. It runs on the home's machine in `~/projects/victor/attn-automations`, beside the weekly Rune sync, on Tuesdays at 10:00 Stockholm time. Its guard runs `git pull --ff-only` and `sdk-parity guard`, so a scheduled run starts only when the newest SDK or the Claude Code that chats run moves. A run the user starts skips the guard and runs the skill all the same. A bump runs in a Builder on ai-sandbox. `attn automation show <id>` prints the definition.

## The nightly matrix

The `SDK parity matrix` job in `.github/workflows/ci.yml` runs `go run ./scripts/sdk-parity matrix` on `ubuntu-24.04` in the nightly full run and on `workflow_dispatch`. `matrix` reads npm for the newest paired release and fetches four CLIs: the pinned one, the newest, `pin.json`'s `floor`, and one release strictly between the floor and the pin, the next one each day, so every supported release runs within as many days as there are of them. A CLI with two roles runs once. Everything after the fetch runs in a user and network namespace that holds only loopback, so no CLI reaches a host even when it ignores the proxy variables; `matrix.txt` starts with the namespace's interfaces.

| Step | Runs | Fails the job when |
| --- | --- | --- |
| Live | the Rust port against the reference on each CLI in every scenario in force; a scenario with a `cli` script on the pinned CLI only | a live channel differs or a run fails |
| Player fidelity | `replay-ts` over every recording | the reference does not reproduce a recording |
| Drift | the reference on the newest CLI and on the floor against every recording of the real CLI | on the newest CLI, a recording shows a break its recording lacks, or the reference fails |

Two lanes run beside each other, and each runs one scenario at a time: the pinned CLI and then player fidelity in one, the other CLIs in the other. A lane uses 1.0 to 1.2 cores (CPU seconds over wall seconds of 10 to 22 scenarios per step, ai-sandbox, 2026-12-27), and the runner has 4 vCPUs. The scenarios tagged `slow` only wait, so they all start first, on every CLI and in player fidelity, the reference and the port at once, and run beside the lanes. `matrix.txt` holds each lane's steps in turn, then the slow scenarios of each step, then the drift step, which reuses the reference runs of the live steps. On SIGINT or SIGTERM the matrix starts no other scenario, ends the runs under way and reports only the scenarios that finished before the signal.

A break is a control request answered with an error either way, a control request neither answered nor cancelled, a result the CLI marks `is_error`, or an entry in `errors.jsonl` (`sdkparity.NewBreaks`). On a CLI newer than the pin the port and the reference can fail alike, so parity cannot see a break there. A break on the floor never fails the job: the floor has risen, and the next bump's floor check moves it up to the oldest paired release that passes.

The matrix diagnoses a failure in pairs and never reruns it: for each scenario that fails, it runs the reference once more on the same CLI. Where the port differed, a paired run that differs from the first reference run means the CLI orders those frames itself. One that reproduces it leaves two causes open: the port, or a race inside the CLI that few runs show, since a race that shows in 1 run in 20 passes a single pair about 19 times in 20. Where the drift found a break, the paired run says whether the break repeats, and where the player did not reproduce a recording, a paired replay says whether it does the second time. `drift.txt` holds the drift step and every channel difference it found; `matrix.txt` holds the whole run and each step's duration. Both upload as the `sdk-parity-matrix-<attempt>` artifact. A red matrix is a failure on `main` for the `sheriff` skill.

## The accounts tier

`sdk-parity accounts` shows what the fake API cannot: Anthropic's real answers. It runs each scenario tagged `live` once with the reference and once with the Rust port, on the pinned CLI. The run's environment is the base one with what the CLI needs to get its own Claude token, and without `ANTHROPIC_API_KEY`, `ANTHROPIC_BASE_URL`, the proxy variables and `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, so the CLI reaches Anthropic with its remote feature flags, as a user's CLI does. `DISABLE_AUTOUPDATER=1` stays, so a run never replaces the pinned CLI. Each run deletes its `HOME`, which holds the tokens, when it ends. The recording and the driver log have them masked.

The `SDK parity accounts tier` workflow, `.github/workflows/sdk-parity-accounts.yml`, runs it on GitHub. Start it from `main` with the branch or commit to test: `gh workflow run sdk-parity-accounts.yml --ref main -f ref=<branch>`. No key is stored. One job builds the port, and the job that may ask for tokens only runs it, so no build script can ask for one. Before each run, the command asks GitHub for a signed statement of which job this is, and the CLI exchanges it at Claude Platform for a token of a service account ([Workload Identity Federation](https://platform.claude.com/docs/en/manage-claude/workload-identity-federation)). The token lasts at most 10 minutes, and the CLI keeps it in the run's `HOME` for the run's later processes. The Console's rule accepts only this workflow file, started by hand from `main`, and the workflow holds the rule's IDs. The report and the recordings upload as the `sdk-parity-accounts-<attempt>` artifact, which is public like the repository.

The tap in front of each CLI process holds every stdin line after the `initialize` request until the CLI answers `initialize`. It forwards them only when that answer's `account` is exactly `{"apiProvider": "firstParty"}`, the account that token gives. A subscription or an API key would add fields, and a CLI with no sign-in adds `"tokenSource": "none"`. Each run's `HOME` starts with no sign-in of its own. On any other answer the tap kills the CLI's process group before any prompt reaches it, and the command stops, since the next run would sign in the same way. The tap counts each process's input, output, and cache-write tokens as they stream. It adds each assistant message's `usage` once per message id. At each `result`, the tap replaces the streamed sum with the result's `modelUsage`, which counts every turn, model, and side request of the process so far. When a run's processes pass `accountsTokenTripwire` (250,000 tokens per run), the tap kills the CLI, even in the middle of a turn, and the run fails. A result with `is_error` also kills the CLI and fails the run with its message, because the reference and the port would show the same error and match. A refused token exchange shows only there. Each process's account, tokens and outcome are in `tap/<n>/accounts.json` under its run root.

The tier compares argv, env, stdin and what each method call returned exactly, so `control/sign-in-and-models` fails when the port parses `accountInfo` or the real `supportedModels` list differently from the reference. Of the yielded messages it compares only the set of kinds each causal thread yielded, because two reference runs differ in everything else: the model's words, whether it thinks first, which adds an assistant message, and whether `rate_limit_event` comes before or after the reply. The set leaves out `system/thinking_tokens` and `system/commands_changed`, which one reference run yielded and its paired run did not. Within each run, the yielded messages must still be the CLI's stdout frames, in order, as `sdkparity.CheckYielded` checks in the live tier. The tier has no `api` channel: recording what the CLI sends Anthropic would need a proxy that sees the token. Where the port differs, the command runs the reference once more and says whether that paired run reproduces the first. If it does not, the CLI or the model varies there, not the port. The command never reruns the port.

`accounts.txt` prints each run's tokens and the total. The recordings keep every frame, `system/init` included, so each shows the tool list and the model.

Receipt: SDK 0.3.353 on CLI 2.1.353, ai-sandbox, 2026-12-19, signed in to a subscription, as the tier then was. The first run, with feature flags off, spent 145,242 tokens over 17 runs, at most 18,243 in one run. The second, with them on and cold caches, spent 318,236 over 20 runs, at most 55,859. The answers `control/sign-in-and-models` records were the same in the reference and the port runs of all three runs that day. The first run's per-scenario totals are on seed s-adx3mz. With a short-lived token, SDK 0.3.356 on CLI 2.1.356 in the GitHub job, 2026-12-23: 158,143 tokens, about $0.05 by the CLI's own `total_cost_usd`.

`turns/thinking-one-number` allows one turn, so it asks a question that takes reasoning and gives the model only the `Read` tool. Every one of 240 runs thought, and none called a tool. Asked for 17 times 3, Haiku thought in 266 of 960 runs with the default tools and in 9 of 960 with `Read` alone, and ended at the turn limit on a tool call in 46 and 8 of them (CLI 2.1.356, 2026-12-23).

## Mutants and unreached branches

`go run ./scripts/sdk-parity mutate` measures how much of the Go port's contract core the corpus pins down. Its judge is the part of the in-force replay that reads no real clock: `TestInForceScenariosReplayOnTheKernel`, `TestInForceScenariosReplayInProcess` and `TestSweepCasesSpawnLikeTheSDK`. The out-of-process replay stays out: its stand-in is the test binary, which a cover build makes write a warning to stderr, and its real timers race on a loaded runner.

It runs the judge once on the unchanged core with a cover profile of `internal/claudesdk`, then once per mutant: a whole mutated file of the core given to `go test -overlay`, so the tree never changes. A mutant is killed when a judge test fails.

| Operator | Mutants |
| --- | --- |
| `drop-env` | each `envTable` row left out |
| `drop-argv`, `swap-argv` | each `argvTable` row left out, and each row swapped with the next |
| `drop-field` | each key of a JSON object the core writes left out: an `initializeTable` row, a json field of an outbound request type or of a struct literal the core marshals, and a `Record` field the core builds or appends |
| `scale-constant` | each duration constant halved and doubled |

The first mutants are the three differences only the harness found in the prototype stand-in: no `CLAUDE_CODE_SDK_READS_SESSION_STATE`, no `systemPrompt` in `initialize` and no `toolUseID` in the permission answer.

An unreached branch is a block of the cover profile no judge test ran, named by its file, its function and its first line of code. `corpus/gaps.txt` notes every surviving mutant and every unreached branch: a line `mutant <name>` or `branch <key>`, then a tab-indented `request: <the scenario that would reach it>` or `reason: <why none can>`. The report, `mutate.txt`, lists each operator's counts, each survivor and unreached branch with its note and the family that owns its row or file, the requests by family, and each killed mutant with the test that killed it, and lists as stale each note that names neither a survivor nor an unreached branch, as when a new scenario answered its request. The command fails when the judge fails on the unchanged core, a prototype mutant survives, a mutant does not compile, or a survivor or an unreached branch has no note. A stale note leaves it green, since a scenario that kills a survivor lands without this run; delete stale notes when you next edit `gaps.txt`. `mutate --branches` runs only the judge with its cover profile and fails on an unreached branch with no note, in about 20 s; the land gate runs it as `make check-sdk-gaps` when a change touches `internal/claudesdk`, `gaps.txt` or `scripts/sdk-parity`.

The `SDK parity mutation` job in `.github/workflows/ci.yml` runs it in the Sunday nightly run (UTC) and on `workflow_dispatch`, and uploads `mutate.txt` and `cover.out` as the `sdk-parity-mutate-<attempt>` artifact. A red run is a failure on `main` for the `sheriff` skill.

## The attn-chat environment and production

`attn-chat` scenarios start the CLI with `startup()`, the chat options attn passes and the environment above. A production chat still differs:

| Production | attn-chat runs | What it changes |
| --- | --- | --- |
| No `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` or `DISABLE_AUTOUPDATER` | both set | Without them each CLI process tries `api.anthropic.com:443` five times (three with `DISABLE_TELEMETRY=1`), which the refusing proxy logs, so `record` rejects the run. The CLI then also reports `analytics_disabled` and `product_feedback_disabled` false, adds a telemetry plugin and a skill to `system/init`, sets `feedback_mode.kind` to `post`, and sends a first request 1,225 bytes shorter. Stdout kinds and argv do not change. |
| Subscription sign-in | `ANTHROPIC_API_KEY` and `ANTHROPIC_BASE_URL` for the fake API | `apiKeySource`, `tokenSource` and subscription-only behaviour, which no tier covers (D19). |
| The daemon's environment, the user's `HOME`, `PATH` and settings | the fixed base, a scratch `HOME`, `USER=sdk-parity` | settings, memory, skills and plugins the user has. |
| The real `ATTN_TERMINAL_ID`, `ATTN_WRAPPER_PATH` and credential, and attn's MCP server | fixed values, no wrapper path, and a fake `attn` server with one tool | the tool list the model sees. |

Receipt: a draft of `attn-chat/text` with and without the two variables, three reference runs each, SDK 0.3.353 on CLI 2.1.353, ai-sandbox (Linux), 2026-12-19. The refused hosts and the diffs are on seed s-9mh681.
