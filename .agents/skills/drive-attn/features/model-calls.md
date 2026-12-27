# Model calls

A paired program calls a model through attn by sending instructions and input
and receiving a tool-free text answer with no memory of other calls. attn
supplies the harness sign-in and default harness and model. While model calls
are in use, attn keeps one warm `claude` spare waiting so calls wait only for
the model. Attn Lens refines dictation this way, and attn's own background tasks
(such as session titles and the attention supervisor) are logged as model calls
too, with task and cost.

## Sub-features

- `model-call`: paired programs invoke a tool-free model call over stdin/stdout JSON with `attn model call --token-stdin` and receive harness, model, text, and timing.
- `model-call-target`: callers may pick a harness and a tier or model, falling back to `model_calls.agent`, `new_session_agent`, `model_calls.model`, or the standard tier.
- `model-call-limit`: every call requires a `limit_ms` timeout; exceeding it or stopping the command ends the call and its process.
- `model-call-refusals`: invalid inputs, conflicting tier/model, unknown tokens, unavailable harnesses, concurrency limits, or disabled headless tasks fail cleanly on stderr.
- `model-call-spare`: keep one warm, tool-free Claude process waiting while a sender is paired and recently active so calls avoid startup latency.
- `model-call-codex`: run Codex model calls as ephemeral tool-free conversations on the profile's shared app-server when running, or cold otherwise.
- `model-call-log`: write one summary line per call to the daemon log with caller, model, timing, tokens, cost, and outcome, omitting all prompt and response text.
- `model-log`: inspect a profile's recent model calls (retained 30 days) with `attn model log`, filtering by time window, task, or paired sender.
- `model-call-tasks`: record attn's own background model calls (classifier, titles, activity, attention supervisor, session instructions, editor refinement) alongside paired-sender calls, pricing unpriced harnesses.
- `model-call-report`: outposts report their local model calls to the home so all profile calls appear once in the home's log.
- `model-costs`: summarize model call usage and costs by task and purpose over 1–30 days via `attn model costs` and Settings → Agents → **Costs**.
- `notice-runs`: track agent runs started solely by attention supervisor notices (including from outposts) alongside model call costs when `attention_supervisor` is on.

## How to get to it

### People

- Paired programs: pair a program (Attn Lens, a script) with `attn send pair` and approve it in the app ([quick-capture.md](quick-capture.md)).
- **Settings → Background agents**: "Session activity model" chooses the provider and model for `session-activity` ([settings.md](settings.md)).
- **Settings → Agents → Costs** (`settings.nav.costs`, `native/crates/attn-app/src/settings/costs.rs`, visible while `attention_supervisor` is on): stretch selector `settings.costs.stretch.{1,7,30}`, task rows `settings.costs.task.<task>` (and `settings.costs.task.paired-sender.<purpose>`), and notice-run tiles `settings.costs.notice-runs.{runs,agents,tokens,cost}`.
- Their own shell: `attn settings set model_calls.agent <harness>`, `attn settings set model_calls.model <tier|model>`, `attn settings set session_cost.price.<model> <pricing>`, plus the `attn model` verbs below.

### Programs

- `attn model call --token-stdin` (`cli/attn/src/commands/model.rs`, `rust/attnd/src/monitor/model_calls.rs`): reads a paired sender token and one JSON request (`purpose`, `system`, `input`, `limit_ms`, optional `harness`, `tier` or `model`) and prints one JSON answer line.

### Agents

- `attn model` (`cli/attn/src/commands/model.rs`, `rust/attnd/src/home/analytics.rs`):
  - `log [--since <duration>] [--task <task>] [--sender <name>] [--profile <name|id>] [--json]`
  - `costs [--days <n>] [--profile <name|id>] [--json]`
- Agents in sessions use `attn vision-check` for their own model questions.

## Driving it

Preconditions:

- An instance (`make install INSTANCE=<name>`), launched with `bridge --launch ping`.
- The real harnesses and headless tasks on before the launch, so the daemon starts with them: give `claude` and `codex` signed-in scratch homes and wrappers as [agent-tools.md](agent-tools.md)'s preconditions do, then `echo "export ATTN_HEADLESS_TASKS=on" >> $DRIVE_ENV`. Each call spends real tokens; keep the text synthetic.
- Pair: `./attn send pair --name Probe --json > $P/pair.out &`, then `bridge wait '{"target":{"key":"sender-pairing-dialog"}}'` and `bridge press '{"target":{"key":"sender-pairing.allow"}}'`. The token is `token` on the second line of `$P/pair.out`.
- The daemon's pid is in `~/.attn-<name>/attn.pid`. The spare is its child whose command has `--await-claim`.

Recipes:

- **The spare.** Within a few seconds of pairing, with the app open, `ps -ax -o pid=,ppid=,stat=,time=,command=` shows a `claude ... --tools= ... --await-claim` under the daemon, with no `--model` and no `--system-prompt`. Its state is `S`, and its CPU time grows by about a third of a second in 10 minutes. `ls -l /proc/<pid>/cwd` (Linux) or `lsof -a -d cwd -p <pid>` (macOS) shows an `attn-one-shot-*` folder in the temp folder, gone after the call.
- **A call on the defaults.** `{ echo "$TOKEN"; echo '{"purpose":"drive","system":"Answer with one word.","input":"What color is a clear daytime sky?","limit_ms":60000}'; } | ./attn model call --token-stdin` prints `{"harness":"claude","model":"sonnet","model_ms":<n>,"text":"Blue"}` and exits 0. `grep 'model call: sender' ~/.attn-<name>/daemon.log | tail -1` shows `spare=true` and none of the call's text. A new spare is running.
- **Codex cold.** With no Codex session open, add `"harness":"codex","tier":"light"`: the line names `codex` and `gpt-6-luna` and has no `model_ms`. The log shows `spare=false`, and the claude spare keeps running. While it runs, `ps` shows `codex exec ... -c instructions="Answer with one word." ... -` with no input in its arguments.
- **OpenCode.** With `opencode_terminal_enabled` on and `ATTN_OPENCODE_EXECUTABLE` naming an OpenCode signed in to a provider, add `"harness":"opencode","model":"<provider>/<model>"`, or `"tier":"light"`, which picks the provider model whose own id the shipped rules put in that tier. The daemon log shows `opencode: started the server of profile <profile id>` unless a session of that profile already runs it, then the call's line. The answer comes in a few seconds, and about 2 s later, when no session uses the server, the log shows `stopped the server ... nothing uses it`. Afterwards no `ses_attncall` row is left in any `session_v2` table under `~/.attn-<instance>/opencode/*/opencode.db`, and `pgrep -fl opencode` lists only the servers that terminal sessions use. An unknown model gives `opencode: headless agent model is invalid or unavailable`.
- **Codex on the shared app-server.** Open a Codex session (`go run ./scripts/wsctl add-session --cwd <dir> --agent codex`) and wait for `shared Codex: started the app-server` in the daemon log. The same call answers, the log shows `spare=false`, `ps` shows no Codex process besides the shared app-server, and `go run ./scripts/wsctl list` shows no session for the call. A call with `"limit_ms":3000` and a long essay to write ends at the limit with `limit`.
- **A large input.** An `input` of 1,048,576 characters, built into the request JSON by a script (ordinary words, such as `("the sky is blue. "*70000)[:1048576]` in Python: Claude refuses a megabyte of one repeated letter), answers on Claude and on Codex, cold or on the shared app-server. On Codex one character more fails with `headless agent input is longer than the harness accepts`.
- **Settings.** `./attn settings set model_calls.agent codex` ends the spare (`model call spare: ending the claude spare: codex cannot start ahead`). With `model_calls.model light`, a call naming nothing answers from codex's light model. Set both back to empty: a spare starts again.
- **Limit.** `"system":"Write a 2000-word essay.","limit_ms":1500` prints `{"error":"the model did not answer within 1.5s","harness":"claude","limit_ms":1500,"model":"sonnet"}` and exits 1; no claude is left running for it.
- **Refusals.** `"tier":"light","model":"opus"` gives `model call: name a tier or a model, not both`; a name attn does not know, such as `gemini`, gives `model call: "gemini" does not answer model calls; model calls are answered by claude or codex or opencode`, without `or opencode` while `opencode_terminal_enabled` is off. With `chat_agents_enabled` on, `opencode_terminal_enabled` off, `new_session_agent` set to `opencode` and `model_calls.agent` empty, a call naming nothing gives `model call: model calls default to the new-session agent "opencode", which does not answer model calls; set model_calls.agent to claude or codex`; `"input":""` gives `model call: input must not be empty; send the text the model answers`.
- **Headless tasks off.** Replace `ATTN_HEADLESS_TASKS=on` with `off` in the env file, quit the app with `./attn instance stop-app`, stop the daemon with `"$(./attn instance resolve --field appDaemon)" daemon stop`, and launch again. The spare does not start, and a call prints `model call: ` and the headless-tasks refusal, exit 1.
- **The log.** After the calls above, `./attn model log` prints a table with `TIME TASK SENDER PURPOSE HARNESS MODEL TOOK MODEL TIME TOKENS IN TOKENS OUT COST OUTCOME`, newest first: the limit call says `limit`, a call whose command you stopped with ctrl-c says `stopped`, and a refused call has no row. `--json` prints the same rows as one array; `grep` it for the call's input text to see it absent. `--sender Probe` keeps that sender's rows.
- **Attn's own calls.** Open a Codex session and give it a prompt: `./attn model log --task session-title` shows its title call with `~$` before the cost, and `--task classifier` the call that judged its stop. With `activity.enabled` on and the app watching, `--task session-activity` fills too.
- **Costs.** After the calls above, `./attn model costs --days 7` prints a table `TASK PURPOSE CALLS TOKENS IN TOKENS OUT COST`, one row per task and per paired-sender purpose, whose sums match `./attn model log --since 168h --json` summed by task and purpose. With `attention_supervisor` off it ends there; `./attn settings set attention_supervisor true` adds `Runs the supervisor's notices started in the last 7 days` and a line such as `No runs.` or `2 runs in 1 agent: ... tokens in, ... out, $0.0123`. `--days 31` exits 1 with `days must be 1 to 30, the days attn keeps model calls, not 31`. In the app, the nav has no `settings.nav.costs` until the flag is on; then press it, and `settings.costs.task.<task>` rows name each task with its calls, tokens and cost. Press `settings.costs.stretch.30`: the rows match `./attn model costs --days 30`, and the page reads nothing more while it sits idle.
- **Proof.** Keep each command, its output and exit code, and the log lines.

## Contexts

- **Linux**: the daemon and CLI run the same way; pairing uses the app's `sender-pairing-dialog` (which also runs on Linux under Xvfb).
- **Outposts**: paired senders' calls run on the home where the sender is paired, not on outposts. Outposts report their own session model calls and notice runs back to the home so they appear once in `attn model log` and `attn model costs`.
- **Performance and idle cost**: the spare holds about 125 MB and uses about 0.33 CPU s every 10 minutes while it waits for a call. It exits 4 hours after the last user presence or call, when the last sender is unpaired, when headless tasks are turned off, or when the default harness cannot start ahead.
- **Harnesses**: Claude answers from the spare. Codex answers on the shared app-server while running (keeping `config.toml` settings) or cold via `codex exec`, and always includes `AGENTS.md` from `CODEX_HOME`. OpenCode answers on the calling profile's server in an ephemeral tool-free conversation that is deleted afterward. Plugin harnesses do not answer model calls.

## Tests

- Stack: `cmd/attnd/model_call_stack_test.go`, `cmd/attnd/model_call_outpost_stack_test.go`, `cmd/attnd/notice_run_outpost_stack_test.go`.

## Gotchas

- The spare starts only after the app reports the user present, or after a call. Right after a daemon restart there is none until then; the first call runs cold.
- `ATTN_HEADLESS_TASKS` in the daemon's environment beats the `headless_tasks.enabled` setting, so turn tasks off in the env file, not with `attn settings set`.
- `tokens_in` counts cached input too, as Claude and Codex report it; pricing splits the cached part out.
- `attn model log` outside a session with two profiles needs `--profile`, as `attn send senders` does.
- Working but wrong: a caller's text in the daemon log or the model log, or a spare that holds a second call's conversation. Each spare answers once and exits.
