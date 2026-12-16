# Model calls

A paired program calls a model through attn: it sends its own instructions
and input, and gets the model's text answer, with no tool that reaches outside
the call and no memory of other calls. attn supplies the harness's sign-in and,
for what the call leaves out, the harness and model the user chose. While model calls are in use, attn
keeps one `claude` started and waiting, the model call spare, so a call waits
only for the model. Attn Lens refines dictation this way. attn's own tasks, such as session titles and the attention supervisor, are model calls too, and the model call log lists them all with their task and cost.

## Sub-features

- `model-call`: `attn model call --token-stdin` reads the token, then one JSON request, and prints one JSON line with `harness`, `model`, `text` and `model_ms`.
- `model-call-target`: a call may name a `harness`, and a `tier` or a `model`. What it leaves out comes from `model_calls.agent` (empty: `new_session_agent`) and `model_calls.model` (empty: the standard tier). A tier resolves through the harness's model tiers, with a fallback per tier when discovery fails.
- `model-call-limit`: `limit_ms` is required. Past it, the line has `error` and `limit_ms`, and the command exits 1. Stopping the command ends the call and its process.
- `model-call-refusals`: tier and model both named, an unknown tier, an empty `input`, a harness that is not installed, a ninth call while eight run, headless tasks off, and a token attn does not know, each one line on stderr and exit 1.
- `model-call-spare`: one `claude` with stream-json input and no tools, started while a sender is paired, headless tasks are on, the default harness is Claude, and the user was present or a call arrived within 4 hours. A call takes it, and attn starts the next one at once.
- `model-call-codex`: a Codex call runs as one ephemeral, tool-free conversation on the sender's profile's shared Codex app-server while that server runs, and cold through `codex exec` otherwise. attn starts no Codex process for it.
- `model-call-log`: one daemon log line per call, `model call: sender=... purpose=... harness=... model=... spare=... took=... model_ms=... tokens_in=... tokens_out=... cost_usd=... outcome=...`, with no instructions, input or answer.
- `model-log`: `attn model log [--since <duration>] [--task <task>] [--sender <name>] [--profile <name|id>] [--json]` lists the profile's newest 100 calls (`protocol.ModelCallLogNewest`) from the `model_calls` table, or with `--since` every call of that stretch (`window_ms` on the wire, applied by the daemon in the query), newest first; a table of exactly 100 rows ends with a stderr line naming `--since`. Each row has `at`, `task`, `sender` and `purpose` (paired-sender calls only), `session_id` (the session a task's call was about), `harness`, `model`, `took_ms`, `model_ms` (absent when not reported), `tokens_in`, `tokens_out`, `cost_usd` (absent when unpriced), `usd_source` (`reported`, `priced`, `unpriced`), `outcome` (`answered`, `failed`, `limit`, `stopped`). The table's COST shows `~` before a priced cost and `-` for none. One row per call that ran, written when it ends; refused calls have none. Rows older than 30 days are pruned hourly (`model_call_log_prune`), and deleting the profile deletes its rows.
- `model-call-tasks`: every call through the headless entry point (`d.headless`, `internal/daemon/headless.go`) and every call the attention supervisor makes to a model of the home's brout routing list is a row too, with its `task`: `classifier`, `paired-sender` (a paired program's call), `session-title`, `session-activity`, `attention-supervisor` (harness `brout`), `session-instructions`, `editor-refine` (a markdown refinement). A call whose harness reports no USD, such as Codex or a routed model that reports none, is priced with `sessioncost.Price` and the `session_cost.price.<model>` overrides. Each row also writes one `model_call` record to the `run` analytics stream, and an `attention_verdict` record carries its calls' summed tokens and cost.
- `model-call-report`: an outpost sends each call it makes (titles, Codex session instructions) to the home as `model_call_report` with a report id; the home keeps one row per id, however often the report arrives.
- `model-costs`: `attn model costs [--days <n>] [--profile <name|id>] [--json]` and Settings → Agents → **Costs** answer `model_costs` (`internal/daemon/model_costs.go`), which sums the `model_calls` rows of the last `days` (1 to 30, default 7 on both) by task, and a paired sender's by purpose, costliest first: calls, tokens in and out, `cost_usd` over the calls with a cost, and `has_unpriced_usage` when some have none (`*` after the cost on the page and in the table). While `attention_supervisor` is on, the answer also has `notice_runs`, the `notice_runs` rows of that stretch: runs, agents (distinct sessions), tokens and cost; off, it has none. The page is in the nav only while `attention_supervisor` is on, reads once when it shows and again when its stretch changes, and moves to Agents and models when the flag goes off under it.
- `notice-runs`: each agent run that the attention supervisor's notices alone started (`started_by` `supervisor` in the `run` analytics record) is a row of the home's `notice_runs` table: its session, end, tokens and cost, with no cost when its model is unpriced. The link to the verdict that sent the notice is in the `run` analytics record. Rows are pruned with the model call log (`model_call_log_prune`), and deleting the profile deletes its rows. A run ends on its session's machine, so an outpost sends its notice runs as `notice_run_report` with a report id, and the home keeps one row per id.

## How to get to it

### People

- A program the user paired with `attn send pair` (Attn Lens, a script), allowed in the app's approval dialog, as [Quick capture](quick-capture.md) describes.
- Settings: `model_calls.agent` and `model_calls.model`, through `attn settings set`. The settings dialog has no control for them.
- Settings → Background agents, "Session activity model": the provider and model of the `session-activity` task; [settings.md](settings.md) "The model picker" has its provider rows and runners.

- Settings → Agents → **Costs** (`settings.nav.costs`, `native/crates/attn-app/src/settings/costs.rs`), while `attention_supervisor` is on: the stretch `settings.costs.stretch.{1,7,30}` beside the heading, one row `settings.costs.task.<task>` (or `settings.costs.task.paired-sender.<purpose>`) for each task, and the tiles `settings.costs.notice-runs.{runs,agents,tokens,cost}`.

### Agents

- `attn model costs` sums the same rows from a session.
- `attn model log` (`cli/attn/src/commands/model.rs`) lists the profile's calls from a session. Agents in sessions use `attn vision-check` for their own model questions.

## Driving it

Preconditions:

- An instance (`make install INSTANCE=<name>`), launched with `bridge --launch ping`.
- The real harnesses and headless tasks on before the launch, so the daemon starts with them: give `claude` and `codex` signed-in scratch homes and wrappers as [agent-tools.md](agent-tools.md)'s preconditions do, then `echo "export ATTN_HEADLESS_TASKS=on" >> $DRIVE_ENV`. Each call spends real tokens; keep the text synthetic.
- Pair: `./attn send pair --name Probe --json > $P/pair.out &`, then `bridge wait '{"target":{"key":"sender-pairing-dialog"}}'` and `bridge press '{"target":{"key":"sender-pairing.allow"}}'`. The token is `token` on the second line of `$P/pair.out`.
- The daemon's pid is in `~/.attn-<name>/attn.pid`. The spare is its child whose command has `--input-format stream-json`.

Recipes:

- **The spare.** Within a few seconds of pairing, with the app open, `ps -ax -o pid=,ppid=,stat=,time=,command=` shows a `claude --print ... --disallowedTools * ... --input-format stream-json` under the daemon, with no `--model` and no `--system-prompt`. Its state is `T`, stopped, and its CPU time does not grow. With `ANTHROPIC_API_KEY` in the env file it runs with `--bare` and stops the same way.
- **A call on the defaults.** `{ echo "$TOKEN"; echo '{"purpose":"drive","system":"Answer with one word.","input":"What color is a clear daytime sky?","limit_ms":60000}'; } | ./attn model call --token-stdin` prints `{"harness":"claude","model":"sonnet","model_ms":<n>,"text":"Blue"}` and exits 0. `grep 'model call: sender' ~/.attn-<name>/daemon.log | tail -1` shows `spare=true` and none of the call's text. A new spare is running.
- **Codex cold.** With no Codex session open, add `"harness":"codex","tier":"light"`: the line names `codex` and `gpt-6-luna` and has no `model_ms`. The log shows `spare=false`, and the claude spare keeps running. While it runs, `ps` shows `codex exec ... -c instructions="Answer with one word." ... -` with no input in its arguments.
- **OpenCode.** With `opencode_terminal_enabled` on and `ATTN_OPENCODE_EXECUTABLE` naming an OpenCode signed in to a provider, add `"harness":"opencode","model":"<provider>/<model>"`, or `"tier":"light"`, which picks the provider model whose own id the shipped rules put in that tier. The daemon log shows `opencode: started the server of profile <profile id>` unless a session of that profile already runs it, then the call's line. The answer comes in a few seconds, and about 2 s later, when no session uses the server, the log shows `stopped the server ... nothing uses it`. Afterwards no `ses_attncall` row is left in any `session_v2` table under `~/.attn-<instance>/opencode/*/opencode.db`, and `pgrep -fl opencode` lists only the servers that terminal sessions use. An unknown model gives `opencode: headless agent model is invalid or unavailable`.
- **Codex on the shared app-server.** Open a Codex session (`go run ./scripts/wsctl add-session --cwd <dir> --agent codex`) and wait for `shared Codex: started the app-server` in the daemon log. The same call answers, the log shows `spare=false`, `ps` shows no Codex process besides the shared app-server, and `go run ./scripts/wsctl list` shows no session for the call. A call with `"limit_ms":3000` and a long essay to write ends at the limit with `limit`.
- **A large input.** An `input` of 1,048,576 characters, built into the request JSON by a script (`"x"*1048576` in Python), answers on Claude and on Codex, cold or on the shared app-server. On Codex one character more fails with `headless agent input is longer than the harness accepts`.
- **Settings.** `./attn settings set model_calls.agent codex` ends the spare (`model call spare: ending the claude spare: codex cannot start ahead`). With `model_calls.model light`, a call naming nothing answers from codex's light model. Set both back to empty: a spare starts again.
- **Limit.** `"system":"Write a 2000-word essay.","limit_ms":1500` prints `{"error":"the model did not answer within 1.5s","harness":"claude","limit_ms":1500,"model":"sonnet"}` and exits 1; no claude is left running for it.
- **Refusals.** `"tier":"light","model":"opus"` gives `model call: name a tier or a model, not both`; a name attn does not know, such as `gemini`, gives `model call: "gemini" does not answer model calls; model calls are answered by claude or codex or opencode`, without `or opencode` while `opencode_terminal_enabled` is off. With `chat_agents_enabled` on, `opencode_terminal_enabled` off, `new_session_agent` set to `opencode` and `model_calls.agent` empty, a call naming nothing gives `model call: model calls default to the new-session agent "opencode", which does not answer model calls; set model_calls.agent to claude or codex`; `"input":""` gives `model call: input must not be empty; send the text the model answers`.
- **Headless tasks off.** Replace `ATTN_HEADLESS_TASKS=on` with `off` in the env file, quit the app with `./attn instance stop-app`, stop the daemon with `"$(./attn instance resolve --field appDaemon)" daemon stop`, and launch again. The spare does not start, and a call prints `model call: ` and the headless-tasks refusal, exit 1.
- **The log.** After the calls above, `./attn model log` prints a table with `TIME TASK SENDER PURPOSE HARNESS MODEL TOOK MODEL TIME TOKENS IN TOKENS OUT COST OUTCOME`, newest first: the limit call says `limit`, a call whose command you stopped with ctrl-c says `stopped`, and a refused call has no row. `--json` prints the same rows as one array; `grep` it for the call's input text to see it absent. `--sender Probe` keeps that sender's rows.
- **Attn's own calls.** Open a Codex session and give it a prompt: `./attn model log --task session-title` shows its title call with `~$` before the cost, and `--task classifier` the call that judged its stop. With `activity.enabled` on and the app watching, `--task session-activity` fills too.
- **Costs.** After the calls above, `./attn model costs --days 7` prints a table `TASK PURPOSE CALLS TOKENS IN TOKENS OUT COST`, one row per task and per paired-sender purpose, whose sums match `./attn model log --since 168h --json` summed by task and purpose. With `attention_supervisor` off it ends there; `./attn settings set attention_supervisor true` adds `Runs the supervisor's notices started in the last 7 days` and a line such as `No runs.` or `2 runs in 1 agent: ... tokens in, ... out, $0.0123`. `--days 31` exits 1 with `days must be 1 to 30, the days attn keeps model calls, not 31`. In the app, the nav has no `settings.nav.costs` until the flag is on; then press it, and `settings.costs.task.<task>` rows name each task with its calls, tokens and cost. Press `settings.costs.stretch.30`: the rows match `./attn model costs --days 30`, and the page reads nothing more while it sits idle.
- **Proof.** Keep each command, its output and exit code, and the log lines.

## Contexts

- **Linux**: the daemon and CLI run there the same way; pairing needs the app, which also runs on Linux under Xvfb: `attn send pair` shows `sender-pairing-dialog`, and `sender-pairing.allow` answers it.
- **Outposts**: paired senders' calls run on the home, where the sender is paired; an outpost's harnesses do not answer them. The calls an outpost makes for its own sessions (titles, Codex session instructions) appear in the home's `attn model log`, sent as `model_call_report`.
- **Performance and idle cost**: the spare holds about 200 to 300 MB and uses no CPU while it waits: once Claude answers attn's `mcp_status` request, attn stops the spare with SIGSTOP until a call takes it. That holds under `--bare`, which Claude runs with when the environment has an API key or a cloud provider. The spare ends 4 hours after the last report that found the user present, or the last call, when the last sender is unpaired, when headless tasks go off, or when the default harness cannot start ahead.
- **Harnesses**: Claude answers from the spare. Codex answers on the shared app-server while it runs and through `codex exec` otherwise; both declare `exec` and `wait`, a V8 isolate with no file system or network, and on gpt-6.2 models also `send_message_to_user_async`, whose message stays in the call's output (`docs/internal/harnesses/codex.md`, Headless runs). On the shared app-server the conversation keeps the user's `config.toml` settings, such as `developer_instructions`, and every Codex call sends `AGENTS.md` from `CODEX_HOME` (`docs/internal/harnesses/codex.md`). OpenCode answers on the calling profile's server, with its sign-ins, in an archived conversation of its own that allows no tool. It puts the system text before the input and deletes the conversation when the call ends (`docs/internal/harnesses/opencode.md`). Plugin harnesses do not answer model calls.

## Tests

- Stack: `cmd/attnd/model_call_stack_test.go`, `cmd/attnd/model_call_outpost_stack_test.go` (an outpost's report delivered twice), `cmd/attnd/notice_run_outpost_stack_test.go` (an outpost's notice run, its report delivered twice).

## Gotchas

- The spare starts only after the app reports the user present, or after a call. Right after a daemon restart there is none until then; the first call runs cold.
- `ATTN_HEADLESS_TASKS` in the daemon's environment beats the `headless_tasks.enabled` setting, so turn tasks off in the env file, not with `attn settings set`.
- `tokens_in` counts cached input too, as Claude and Codex report it; pricing splits the cached part out.
- `attn model log` outside a session with two profiles needs `--profile`, as `attn send senders` does.
- Working but wrong: a caller's text in the daemon log or the model log, or a spare that holds a second call's conversation. Each spare answers once and exits.
