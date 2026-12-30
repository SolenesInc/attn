# SDK parity

attn drives Claude Code through `rust/attn-claude-sdk`, a Rust port of the contract the TypeScript Agent SDK keeps with the CLI. The port copies one SDK release, the **pin** (`internal/sdkparity/corpus/pin.json` and `PINNED` in `rust/attn-claude-sdk/src/claudesdk/version.rs`).

attn checks parity against the SDK only when attn chooses to upgrade. Until then the port stays on the pinned SDK release, every landing that touches the port replays the port against the committed recordings, and a monthly script checks whether a newer SDK changed anything attn cares about.

| Part | Home |
| --- | --- |
| Vocabulary, recording format, normalizer, diff, manifest, classification | `internal/sdkparity` |
| Scenarios, recordings, attn additions' fixtures, pin, deviations, manifest, classification files | `internal/sdkparity/corpus/` |
| Check, upgrade, verify, fetch, tap, record, fixture, compare, manifest, status | `scripts/sdk-parity` |
| Reference driver | `scripts/sdk-parity/node/driver.mjs` |
| Port's drivers | `rust/attn-claude-sdk/examples/port_driver`, `transcript_call` |
| Options sweep: generators, runner, stand-in CLI, literal reader | `scripts/sdk-parity/sweep*.go`, `scripts/sdk-parity/node/sweep.mjs`, `scripts/sdk-parity/node/options-literals.mjs`, `corpus/sweep.jsonl` |
| Transcript functions: runner, driver, cases | `scripts/sdk-parity/transcripts.go`, `scripts/sdk-parity/node/transcripts.mjs`, `corpus/transcripts/` |
| Declaration reader | `scripts/sdk-parity/node/dts.mjs` |
| Rule probes: generator and declared examples | `internal/sdkparity/probes.go`, `scripts/sdk-parity/node/examples.mjs` |
| Fake model, script and request recorder | `internal/fakeclaudeapi` |
| Fake MCP servers a scenario declares | `internal/fakeagent/mcp.go` |
| Stand-ins for `claude`: player and scripted CLI | `internal/fakeagent/claude_recorded.go`, `claude_scripted.go` |
| The spec: behaviour statements citing scenarios, probes, sweep cases and transcript cases | `docs/internal/sdk-contract/<family>.md`, `transcripts.md` |

## The claim and what it leaves out

For every scenario in force, the port puts the same argv, environment and stdin lines in front of the CLI as the SDK at the pin, and gives its caller the same yielded messages, callbacks, method results and error kinds. During an upgrade, `sdk-parity verify` confirms that the pinned SDK reproduces every committed recording and that the port matches the SDK on both the pinned CLI and the oldest supported CLI (`FLOOR`).

The claim does not cover:

- Order between causal threads. The CLI's own concurrency orders a subagent's frames against the main thread's, control requests against messages, and side requests against the main conversation, so the live tier compares each thread in order and ignores interleaving across threads.
- Error message text. attn writes its own; only error kinds and their data are compared.
- Timing, except in scenarios tagged `timing`, within a measured window.
- The 10-minute default run-end ceiling itself. Ceiling scenarios set `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` to 1,000, 2,000 or 0 so verification stays under 10 minutes.
- What Anthropic's servers do. Every run except the hand-started accounts tier talks to attn's fake API.
- CLI behaviour that only a subscription sign-in shows, such as the 1-hour cache TTL. No scripted run signs in to a subscription.
- CLI behaviour that remote feature flags turn on. Every run except the accounts tier sets `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`. Every run sets `DISABLE_AUTOUPDATER=1`.
- SDK behaviour that `sdk.d.ts` does not declare and no scenario reaches yet.
- The order of two errors when an exit or an abort ends a query with a claim under way. The reference reports the query's error before `claimed`'s; the port settles `claimed` first, and the replay driver orders the two to match (`lifecycle/spare-claim-open-at-exit`, `lifecycle/spare-claim-open-at-abort`, `lifecycle/spare-claim-settings-refused-at-exit`).
- Known differences that attn does not reach. Seed `s-mgx9k5` in attn's garden lists them with their evidence; 0 `planned` rows in the classification files does not mean no difference is known.
- Surface the port leaves out: the bridge, browser and extract entry points, the `@alpha` Remote Control host and session store, the settings helpers, internal-only control subtypes, and the functions that list, read, change and fork sessions, such as `listSessions` and `forkSession`.

## Tiers

| Run | The CLI side | Channels compared | When |
| --- | --- | --- | --- |
| Process replay | the player or the scripted CLI, as executables the port starts | argv, env, stdin, lifecycle, stderr, yielded, callbacks, calls, errors (without `spawnClaudeCodeProcess` callback input) | every landing touching the port, and CI |
| Chat replay | the player under a real harness host, behind attn's chat on a real chat log | argv, env, stdin, lifecycle | CI, `land` |
| Monthly check (`sdk-parity check`) | the player, running the newest SDK against the committed recordings | replay channels and stdout, options sweep, transcript cases, top-level API surface, env identity, installed CLI's `oldestDesktopSdk` | monthly shell-command automation on the home (0 tokens) |
| Upgrade verification (`sdk-parity verify`) | the player (for SDK and port replay) and the real pinned and floor CLIs through the tap against the fake API | every channel | once per upgrade, under 10 minutes |
| Accounts | the real pinned CLI against Anthropic's API, with a short-lived token | argv, env, stdin, calls, the kinds of yielded messages each thread holds | GitHub, started by hand only when an upgrade touches what the fake API cannot show |

`sdkparity.Tier` selects the channels: `Replay`, `ChatReplay`, `Live` or `Accounts`.

## Channels

A recording is a folder `corpus/recordings/<family>/<name>/`, one file per channel. Recordings made on earlier SDK/CLI releases stay beside newer ones after an upgrade when the newer SDK still reproduces them.

| File | Channel | Holds | Compared |
| --- | --- | --- | --- |
| `meta.json` | — | SDK and CLI versions, platform, scenario SHA-256, longest run's duration, count of identical runs | never |
| `spawn.json` | `argv`, `env` | one entry per CLI process: argv after the executable, env as `+K=V`, `~K=V` and `-K` against the base environment, cwd | exact |
| `wire.jsonl` | `stdin`, `stdout`, `lifecycle`, `stderr` | `{seq, t, proc, dir, line}` with `dir` `in`, `out`, `stdin_end`, `signal`, `death`, `exit` or `stderr`; `t` in ms since process start; `raw` for non-JSON lines, `unterminated` when no trailing newline | stdin, lifecycle and stderr in order; stdout in order within each causal thread |
| `yielded.jsonl` | `yielded` | each message the caller received | in order; per causal thread in the live tier |
| `callbacks.jsonl` | `callbacks` | each callback's input beside the driver's answer, and each `abort` | in order |
| `calls.jsonl` | `calls` | each `Query` method's result or `threw`, a prewarm entry's claim result as `claimed`, and a claim that throws as `claim` | in order |
| `errors.jsonl` | `errors` | the error that ended the query, startup or a call: `source`, `name`, `instanceOf`, `reason`, and data fields; omits `message`, `telemetryMessage` and `stack` | exact, without the port's `message` (`error-text`) |
| `api.jsonl` | `api` | one summary per request the CLI sent the fake API, with its lane (`answered_by`) | per lane, as a sorted list |

JSON compares by meaning: key order is ignored, array order kept. A causal thread is the main thread, the control frames, each `parent_tool_use_id` or each `task_id`. In the live tier, `sdkparity.CheckYielded` also verifies that yielded messages match the CLI's stdout JSON lines minus `control_*`, `keep_alive`, `transcript_mirror` and `sdk_host_only` frames.

## Normalization

`sdkparity.Normalize` applies one fixed list. A rule exists only for noise two runs showed, and applies only to the channels where they showed it.

| Rule | Channels |
| --- | --- |
| UUIDs, `msg_` and `toolu_` ids, and values of `request_id`, `task_id`, `parent_task_id`, `waiting_task_ids`, `backgroundTaskId`, `agent_id`, `agentId`, `agentID`, `run_id`, `runId` and `x-claude-code-agent-id` become ordinals per kind by first appearance; the same value under another key gets the same ordinal | all |
| An environment variable value that exactly equals the recording's own `Meta.SDK` (such as `+CLAUDE_AGENT_SDK_VERSION=0.3.356`) becomes `<sdk>`, so recordings stay valid when the pin moves while a port that sends another version than its own still differs | env |
| `__CF_USER_TEXT_ENCODING` leaves the env delta and `spawnClaudeCodeProcess` callback env list | env, callbacks |
| `written_at`, `timestamp`, `start_time`, `end_time`, `total_cost_usd`, `costUSD`, `fast_mode_state`, `pid`, `durationSeconds`, numbers under keys ending in `_ms` or `Ms`, and `length` on `parts` entries become `<volatile>`; ISO times become `<time>`; the messaging socket path becomes `<sock>` | stdout, yielded, callbacks, calls, errors |
| 64-character hex digests become `<hex64>`; numbers in `<…_ms>` tags and after `…_ms: ` become `<volatile>`; the date in `Today's date is <YYYY-MM-DD>.` becomes `<date>` | stdout, stderr, yielded, callbacks, calls, errors, api |
| `x-claude-code-session-id`, `x-stainless-retry-count`, `x-stainless-runtime-version` and `content-length` headers leave | api |

Stdin, argv, env variable names and the `initialize` request stay exact. `sdkparity.Portable` replaces the run root with `<root>`, its slug with `<root-slug>`, `/tmp/claude-<uid>` with `<cli-temp>`, loopback ports with `<port>`, and API keys or tokens with `<secret>`. `TestEveryRecordingIsPortable` fails if a machine path remains. `sdkparity.MaskRunIDs` replaces task and agent ids inside longer strings with `<run-id>`.

## Model requests

A recording keeps the CLI's text as the CLI wrote it: the system prompt, tool and command descriptions, messages, and the CLI's own refusals and errors. `sdkparity.SummarizeRequest` keeps each request's whole body and its headers, with `authorization` and `x-api-key` as `<secret>` and `anthropic-beta` split into tokens.

## Scenario vocabulary

A scenario is `corpus/scenarios/<family>/<name>.json`; its folder is its family. Names of options, methods, hook events and messages are the TypeScript SDK's. `sdkparity.ParseScenario` rejects unknown keys and impossible steps.

| Key | Holds |
| --- | --- |
| `tags` | `live` (also runs in the accounts tier), `timing` (lifecycle times compared), `slow` (waits on a long real timer, such as the 65 s `SessionStart` hook in `lifecycle/startup-hook-time-uncounted`, so process replay skips it) |
| `changelog` | changelog entries the scenario shows, such as `0.3.346#9` |
| `files` | files written under the run root before the first query; each path starts with `work/` |
| `queries` | one entry per `query()`, `startup()` or `prewarm()`, run in order |
| `queries[].entry` | `query` (default), `startup` or `prewarm` |
| `queries[].aborted` | `true` aborts `abortController` before calling the entry point |
| `queries[].startupTimeout` | milliseconds passed to `startup()` or `prewarm()` as `initializeTimeoutMs` |
| `queries[].claim` | `ClaimOptions` by TypeScript name (`cwd` under `work/`) |
| `queries[].prompt` | `string` or `stream` |
| `queries[].options` | `Options` by TypeScript name; supports `$session:N`, `$mcp:<name>`, `$parent:<NAME>`, and `spawnClaudeCodeProcess: true` |
| `queries[].steps` | caller steps in order: `send`, `await`, `call`, `resolve`, `release`, `pause`, `resume`, `end`, `spare`, `kill` |
| `callbacks` | `canUseTool`, `hooks`, `onElicitation`, `onUserDialog`, `stderr` |
| `model` | fake model rules (`{when: {prompt}, times, reply}`) |
| `mcp` | fake MCP servers (`stdio`, `http`, `sse`, `sdk`, optional `createSdkMcpServer: true`) |
| `cli` | script the scripted CLI runs in place of `claude`; a scenario has `model` or `cli`, not both |
| `parentEnv` | extra environment variables for the driver process (never replacing isolation variables) |

`TestScriptedFramesHaveARealExample` fails on a frame a `cli` script writes whose kind or key path no real recording shows unless the step cites its `sdk.d.ts` declaration row with `"declared": "<row>"`.

## Stand-ins

Two stand-ins replace `claude`, in process (`fakeagent.PlayClaude`, `fakeagent.ScriptClaude`) and as an executable through `fakeagent.Main`:

- The player plays a recording back positionally, stopping with exit 1 if a stdin line arrives out of place or has the wrong kind, and sleeps recorded offsets for `timing` scenarios.
- The scripted CLI runs a scenario's `cli` script.

Both write their own process log, and spawn `claude-exit-observer` to record SIGKILL deaths.

## The options sweep

`corpus/sweep.jsonl` holds what the reference does with every `Options` value, alone and beside each other field, up to the first user line, with the SDK version normalized to `<sdk>`. `scripts/sdk-parity/sweep_generators.go` holds one generator per top-level `member:Options.<field>` row.

`sdk-parity sweep` runs the cases in forward order against `claude-sweep`, checks that every top-level `Options` row has a generator, every string literal from `options-literals.mjs` appears in a case, every generator's `refused` flags and `reaches` channels match, and writes `corpus/sweep.jsonl`. `sdk-parity check` and `sdk-parity verify` compare a candidate or pinned SDK's forward sweep against `corpus/sweep.jsonl` without writing.

## Transcript functions

`copyTranscriptForFork`, `copySubagentsForFork` and `readUsageStats` (`rust/attn-claude-sdk/src/claudesdk/transcripts`) operate on made-up cases under `corpus/transcripts/<function>/<name>.json`. Never commit a real transcript. `sdk-parity transcripts` records and compares against the Rust example `transcript_call`; `TestEveryTranscriptCaseReplays` replays the committed cases against the port.

## The manifest

`corpus/manifest.json` lists every row of the pinned SDK's contract, sorted by id: `{id, kind, hash, doc}`. `scripts/sdk-parity manifest <sdk-version>` builds it from `dts.mjs`, `package.json`, `manifest.json`, the CHANGELOG clone, and the committed recordings — never from `sdk.mjs`, `core.mjs` or the `claude` binary. `TestManifestHoldsWhatTheRecordingsExercise` verifies that capture rows and exercised rows match the recordings.

## Classification

Every manifest row is classified in `corpus/classification/<family>.txt` as `<row or glob> <status> <reason>`: `planned`, `ported`, `passthrough`, `not-ported`, or `not-applicable`. An exact line beats a glob, and a `ported` line is always exact. `TestEveryManifestRowIsClassified` enforces completeness.

A scenario is in force when every row its recording exercises is `ported`, `passthrough` or `not-applicable`, and no `scenario:<family>/<name> planned <note>` line holds it back.

## Rule probes

`go run ./scripts/sdk-parity probes` generates `probe-<row>.json` scenarios from the manifest for every stdout kind, session state literal, and inbound control request, and deletes probes the manifest no longer calls for. `TestEveryRuleProbeIsGenerated` enforces that the committed probes match the manifest. Probes pin rules and do not count as exercising rows.

## Deviations

`corpus/deviations.txt` lists intentional differences between the port and the reference: `double-sigterm`, `error-text`, and `group-kill`. `Diff` applies each only to matching scenarios and channels.

## The port

The Rust example `port_driver` drives `rust/attn-claude-sdk` through a scenario as `driver.mjs` drives the TypeScript SDK.

| Check | Fails when |
| --- | --- |
| `verify`, `live`, `accounts` | the port differs from the reference on a real CLI |
| `tests/contract.rs` | a dispatch table lacks a manifest row, holds an unknown row, or assigns the wrong family |
| `tests/sweep.rs` | a sweep case whose options are all ported spawns, writes stdin or refuses differently from the reference |
| `TestInForceScenariosReplayThroughTheRustDriver` | a non-`slow` scenario in force differs from its recording on a replay channel |
| `TestEveryTranscriptCaseReplays` | a transcript case differs from its committed answer |
| `TestEveryPortedWireRowIsExercised` | no scenario in force exercises a `ported` row a recording can show |

`make test-rust-claude-sdk` runs the Rust contract/sweep tests and the Go replays (through `scripts/test-go.sh`). `sdk-parity verify` runs the Rust tests and Go replays directly without building `attnd`.

## attn additions

Port API not present in the TypeScript SDK:

| Addition | Why |
| --- | --- |
| `Settings` on `Query` | sends `get_settings` for model discovery; fixture `control/get-settings` |
| `Call` on `Query` | runs a `Query` method by TypeScript name |

Fixtures live in `corpus/fixtures/<family>/<name>.json` with their recorded CLI answers beside them. `TestEveryFixtureIsRecorded` checks each fixture against its spec SHA-256.

## Commands

Run from the repository root (or build once with `go build -o ~/.cache/attn-sdk-parity/sdk-parity ./scripts/sdk-parity`):

- `sdk-parity check [-j N] [--state path] [sdk-version]` downloads only the SDK package (newest on npm by default, without downloading the CLI binary), replays every committed recording through the player (rerunning any differing scenario once alone and reporting it as a finding only when it differs both times, while printing names that differed once), compares the options sweep and transcript cases, checks the six top-level API surface categories (`Options` fields, `Query` methods, exported functions, `HookEvent` literals, control requests, stdout message kinds), checks env identity, and queries the installed Claude Code's `oldestDesktopSdk`. It prints any other declaration changes and the CHANGELOG lines since the pin for context (neither counts as a finding), plus per-step and total times (noting if over 10 minutes without failing). It stores reported findings in `~/.cache/attn-sdk-parity/last-check.json` and exits `0` when there is no new finding, `3` when there is a new finding, and `1` on execution error (writing nothing to the state file).
- `sdk-parity upgrade [-j N] <sdk-version>` fetches the release and its CLI, moves `pin.json` and `rust/attn-claude-sdk/src/claudesdk/version.rs`, replays all committed recordings and re-records (2 parallel runs) only the scenarios that differ or changed, updates stale fixtures, rebuilds `manifest.json`, runs forward `sweep`, updates only changed transcript cases, and lists any unclassified rows (syncing probes automatically when none remain).
- `sdk-parity verify [-j N]` checks classification, builds `port_driver` and `transcript_call`, and runs in parallel lanes: Rust `contract` and `sweep` tests, direct port replay (`TestInForceScenariosReplayThroughTheRustDriver` and `TestEveryTranscriptCaseReplays` without building `attnd`), Go corpus/package tests (`internal/sdkparity`, `internal/sdkparity/corpus`, `internal/fakeagent`, `scripts/sdk-parity`), pinned SDK replay against all committed recordings, forward options sweep validation, `live` on the pinned CLI and on `FLOOR`, and `oldest-sdk` on the pinned CLI. Prints each step's time and the total, noting if over 10 minutes without failing.
- `sdk-parity fetch [sdk-version]` downloads an SDK release, its platform CLI, pinned TypeScript and zod tools, and updates the CHANGELOG clone under `~/.cache/attn-sdk-parity/`, verifying every tarball's `sha512` integrity.
- `sdk-parity record [-j N] [--out dir] [--entrypoint attn|sdk-ts] [family/name ...]` runs the reference twice in parallel on the pinned CLI (or scripted CLI) and writes the recording when both runs match with no refused hosts.
- `sdk-parity replay-ts [--sdk version] [-j N] [family/name ...]` replays an SDK release (pin by default) against committed recordings through the player in parallel.
- `sdk-parity live [--family f] [--cli path] [-j N] [family/name ...]` runs real-CLI scenarios in force (or named scenarios) in parallel with both reference and port on the pinned CLI or `--cli`.
- `sdk-parity sweep` runs the forward options sweep, validates generators, literals, refusals and channels, and writes `corpus/sweep.jsonl`.
- `sdk-parity transcripts [case.json ...]` records and compares transcript cases against `transcript_call`.
- `sdk-parity fixture family/name ...` records an attn addition's fixture (2 runs).
- `sdk-parity account-answers` records the pinned CLI's `initialize` `account` answers (made-up sign-in and signed out, no network) into `internal/fakeagent/journals/claude.accounts.json`. `TestTheStandInClaudeAnswersRecordedAccounts` checks that those accounts are present and that the recorded CLI version is at least `FLOOR` (since `fakeagent.ClaudeVersion` reads it), without tying the file to the pin version.
- `sdk-parity manifest <sdk-version>` rebuilds `corpus/manifest.json` and prints the diff.
- `sdk-parity probes [--manifest path] [--out dir]` synchronizes generated rule probes with the manifest.
- `sdk-parity status [--family f] [--rows]` reports classification counts, unexercised planned rows and in-force scenarios.
- `sdk-parity compare [--tier replay|chat-replay|live|accounts] <want> <got>` prints normalized channel differences between two recordings.
- `sdk-parity timings [--runs N] [--env K=V] <family/name | path.json>` measures lifecycle timing windows.
- `sdk-parity oldest-sdk [--cli path]` queries `get_binary_version` and fails if the pin is below `oldestDesktopSdk`.
- `sdk-parity accounts --port-driver path [--out dir] [family/name ...]` runs the accounts tier inside `.github/workflows/sdk-parity-accounts.yml`.

All commands except `accounts` run against attn's fake API with a refusing proxy (`refused-hosts.log` must stay empty).

## The monthly check

Two automations on the home replace the former weekly agent:

- **`Agent SDK check`**: a scheduled shell-command automation (`5 10 1 * *`, `Europe/Stockholm`, 0 tokens) that fast-forwards `~/projects/victor/attn-automations`, builds `~/.cache/attn-sdk-parity/sdk-parity`, runs `sdk-parity check`, and starts `Agent SDK upgrade question` only on exit code `3`. It fails only when `check` exits neither `0` nor `3`.
- **`Agent SDK upgrade question`**: a manual agent automation that reads the latest output of `Agent SDK check` (`attn automation output <id>`), follows `.agents/skills/sdk-parity-sync/SKILL.md`, and opens one ask for Victor.

`~/.cache/attn-sdk-parity/last-check.json` remembers the reported findings and the last seen `oldestDesktopSdk` so repeated checks with the same findings exit `0`.

## The accounts tier

`sdk-parity accounts` shows what the fake API cannot: Anthropic's real answers, running scenarios tagged `live` on the pinned CLI in `.github/workflows/sdk-parity-accounts.yml`. Neither a schedule nor an upgrade requires it; start it by hand only when an upgrade touches something the fake API cannot show (such as sign-in, the model list, or rate limits).

One job builds `port_driver`, and the runtime job uses GitHub OIDC Workload Identity Federation for a short-lived Claude Platform service-account token (never a subscription). The tap verifies the `initialize` account is `{"apiProvider": "firstParty"}`, enforces `accountsTokenTripwire` (250,000 tokens per run), fails on `is_error`, and uploads `sdk-parity-accounts-<attempt>`.

## The attn-chat environment and production

`attn-chat` scenarios start the CLI with `startup()`, attn's chat options, and the fixed parity environment. A production chat still differs in `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` and `DISABLE_AUTOUPDATER`, subscription sign-in, user `HOME`/settings, and attn's real MCP server (measurements on seed `s-9mh681`).
