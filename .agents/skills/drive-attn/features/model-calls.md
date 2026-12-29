# Model calls

A model call asks a model one question without starting an agent. A program you paired with attn (a paired sender) sends its own instructions and input, and gets a text answer from a model on your harness account. That model has no tools and remembers no other call. attn also makes model calls of its own, such as naming a session. A log and a cost page show what all these calls used.

- **People:**
  - You pair a program with `attn send pair` and allow the program in the app ([quick-capture.md](quick-capture.md)). Once paired, that paired sender can send messages and call models.
  - **Settings → Costs** totals the profile's model calls over the last day, 7 days, or 30 days.
  - In your own shell, run `attn model log` to inspect single calls and `attn model costs` to see the same totals as the Costs page.
  - **Settings → Background agents** chooses the harness and the model that write the activity line, under "Session activity model".
  - Three settings have no control in the settings dialog, so you change them with `attn settings set`. `model_calls.agent` and `model_calls.model` choose the harness and the model for a call that names none, and `headless_tasks.enabled` controls whether attn allows model calls at all.
- **Paired senders:** a paired sender runs `attn model call --token-stdin`, with its token on the first line of stdin and one JSON request after the token.
- **Agents:** agents run `attn model log` and `attn model costs`. Because an agent has no token, it cannot run `attn model call`. To ask a question about an image, an agent uses `attn vision-check` ([vision-check.md](vision-check.md)), and that question does not appear in the log.
- **Triggers:** attn makes model calls of its own to name a session, to judge how an agent turn ended ([agent-state.md](agent-state.md)), to write an activity line, to decide for the attention supervisor ([queue-flow.md](queue-flow.md)), to answer `attn session instructions` about a Codex session, and to refine a passage in the Notebook ([notebook.md](notebook.md)).

## Differs

- **Model call spare:** Claude Code takes time to start, so attn keeps one Claude Code process started as a model call spare, waiting for the next call from a paired sender. The spare has no model and no instructions until a call brings them. Each spare answers one call and ends. attn keeps a spare only while all of these conditions hold:
  - At least one profile has a paired sender.
  - You were at a computer that runs the app, or a paired sender made a call, in the last 4 hours.
  - Calls that name no harness go to Claude Code. Codex and OpenCode cannot wait as a spare.
  - Headless tasks are on.
- **Harnesses:**
  - Claude Code, Codex, and OpenCode answer model calls, and OpenCode answers them only while `opencode_terminal_enabled` is on. A plugin harness answers no model calls.
  - When the profile's shared app-server is running ([shared-codex.md](shared-codex.md)), a call to Codex runs on that server. Otherwise, attn starts a Codex process for that one call. Codex also gives the model the `AGENTS.md` in your Codex home, so the model reads more than the paired sender's own instructions.
  - A call that names a tier gets the model that **Settings → Models** puts in that tier for that harness.
- **attn's own calls:** a call about a session, such as naming the session, goes to the session's own harness, or to another harness if the session's harness answers no model calls. The activity line instead uses the harness and the model set under "Session activity model", and the attention supervisor first asks the models that `brout.config` routes to, when it names any. Refining a Notebook passage follows `model_calls.agent`, as a paired sender's call does, and also counts toward the limit of eight calls at once.
- **Costs:**
  - Claude Code and OpenCode report the cost of a call. For a call with no reported cost, such as every Codex call, attn works out the cost from the tokens and the model's price, and the log puts `~` before that cost.
  - attn stores the cost with each call, so a price you set later does not change earlier calls. Session usage behaves differently ([usage.md](usage.md)).
  - While the attention supervisor is on, Costs also shows notice runs (the agent runs that the supervisor's notices started). Notice runs are not model calls, and attn does not add them to the supervisor's own cost.
- **Log history:** attn keeps each call for 30 days, and deleting a profile deletes its calls. Without `--since`, `attn model log` stops at the newest 100 calls.
- **Profiles:** a paired sender's calls belong to the profile the sender is paired with. In a shell outside attn, `attn model log` and `attn model costs` need `--profile` when more than one profile exists.
- **Outposts:** because a program pairs with the home, a paired sender's calls run on the home. An outpost makes the model calls about its own agents and reports each call to the home, where the log and costs include that call once.

## Traps

- A named instance starts with `ATTN_HEADLESS_TASKS=off`. That variable overrides `headless_tasks.enabled` and makes attn refuse every model call. The checks start the daemon with `ATTN_HEADLESS_TASKS` empty so that `headless_tasks.enabled` decides. Before you clear `ATTN_HEADLESS_TASKS`, point both harnesses at stand-ins, because every model call would otherwise use a real account.
- The mock agent does not answer a paired sender's call. The stand-in in the checks handles the four ways attn starts a harness for a call: a Claude Code model call spare, a Claude Code process started for one call, `codex exec`, and the shared Codex app-server.
- After the daemon starts, no Claude Code model call spare waits until the app reports that you are at the computer or a first call arrives. If a call arrives first, that call takes longer.
- The daemon log has one line for each call from a paired sender. The line says `spare=true` when the model call spare answered. When the spare fails before it takes the call, the line says `spare=false`, and attn answers with a new process.
- A `*` after a cost means that some calls have no price. A paired sender's call that failed, passed its limit, or was stopped also has no price, so one such call puts `*` on the whole row, even when every other call reported its cost.
- **Settings → Costs** reads calls when you open the page or choose another time range. A call that arrives while the page is open does not appear on its own.
- **Settings → Costs** combines input and output tokens into one total and rounds the cost to cents, while `attn model costs` shows input and output tokens separately and prints four decimal places.

## By hand

- **Real models:** this check needs Claude Code signed in to a test account ([Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts)) and a signed-in Codex ([agent-tools.md](agent-tools.md)). Add `export ATTN_HEADLESS_TASKS=on` to the env file, point both harness executables at the signed-in wrappers, and restart the daemon. Pair a program and send a call with synthetic text to each harness. Each answer follows the instructions, and `attn model log` shows real token counts, with a reported cost for Claude Code and a `~` cost for Codex.
- **Codex input limit:** this check needs a signed-in Codex. A Codex call with 1,048,576 characters of ordinary words gets an answer. A call with one more character fails with `headless agent input is longer than the harness accepts`.
- **OpenCode:** this check needs OpenCode signed in to a provider and set in `ATTN_OPENCODE_EXECUTABLE`. A call with `"harness":"opencode"` and a `<provider>/<model>` model gets an answer. Afterward, `opencode` lists no conversation from the call, and the server that attn started for the call stops when no session uses it.
- **Four hours without use:** leave an instance with a paired sender for 4 hours with no input and no model calls. The Claude Code model call spare ends, and the daemon log says `no presence and no model call in 4 hours`. The next input on that computer starts a new spare.
- **Notice runs:** follow the attention supervisor check in [queue-flow.md](queue-flow.md). Once an agent answers the supervisor's notice with a run, `attn model costs` and **Settings → Costs** count that notice run, its agent, its tokens, and its cost.
- **An outpost's calls:** with headless tasks on at an outpost ([outposts.md](outposts.md)), give an agent on the outpost its first prompt. On the home, `attn model log` lists one `session-title` call for that agent, even when the connection drops while the outpost reports the call.
