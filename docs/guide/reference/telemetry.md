# Telemetry

Attn can record how it is used on your home and its outposts and, if you choose,
share that record with Attn's maintainers. Both are off by default. **Settings → Analytics**
shows every record the home holds, exactly as it is stored and sent. A record
made on an outpost shows there once it reaches the home: within 5 minutes while
the outpost is connected, and after it reconnects otherwise. The page names each
outpost it can't reach.

## Settings

| Setting | Default | What it does |
|---|---|---|
| `analytics.enabled` | off | Records usage on the home and each outpost, and gives new sessions `attn vent`. Turn it on in **Settings → Analytics**. The home decides it. |
| `analytics.sharing_enabled` | off | Uploads the outbox to Attn's maintainers. Needs `analytics.enabled`. |
| `analytics.share_vents` | off | While sharing is on, queues each new Attn vent, with its text, for the next upload. While the setting is off, a vent leaves only when you press `x` on the vent. |
| `analytics.tool_vents` | off | Lets new sessions also file tool vents, about the agent's other tools. Tool vents never leave the machine. |

With `analytics.enabled` off, the home and every connected outpost record nothing
and send nothing, regardless of the other settings. An outpost that can't reach
the home can't learn that you turned it off, so it keeps recording to its own
disk until it reconnects. It then deletes what it holds, and none of that reaches
the home or the server.

## What is recorded

Every record is one line of JSON:

```json
{"stream":"bus","seq":2323797,"name":"git.operation.finished","subject":"h:9c1e04b7aa21",
 "at":"2026-10-19T14:02:11Z","bytes":212,
 "props":{"kind":"refresh_repository","status":"succeeded","duration_ms":18,"path":{"s":24}}}
```

| Stream | Records |
|---|---|
| `bus` | Every fact on Attn's event bus, except `vent.*` facts and `session.cost.changed`. The `run` records carry each run's tokens and cost instead |
| `app` | Shortcuts and palette commands used, Settings sections opened, queue advances, the kind of a UI error |
| `cli` | One record per `attn` command, named by its command path as typed (`seed check report`, or `_hook-state` for a harness hook): whether it succeeded, its exit code, what kind of error ended it (`refused`, `failed`, `usage`, `unknown_command`, `unknown_flag`, `missing_value`, `invalid_value`), why the daemon refused it (`invalid_input`, `limit`, `not_found`, `wrong_state`, `not_tender`, `conflict`, `unclassified`), whether an agent or a person ran it, and the agent's harness. A command that an agent runs, including a hook that the agent's harness runs, has the agent's hashed session as its subject, so the record matches that session's facts. A command from a person's shell has no subject. |
| `sample` | One `daemon_start` record each time the daemon starts, a `process` sample every 20 minutes, and records of what bots remember. [Process samples](#process-samples) lists what a `process` sample holds. The `daemon_start` and `process` records of one daemon run have that run's hashed run id as their subject, a random id the daemon makes at start. `daemon_start` says how the previous run ended (`previous_end`): `stopped` on purpose, with who stopped it in `stop_reason` (`stop` for `attn daemon stop`, why `attn daemon ensure` replaced it, such as `source_fingerprint_mismatch`, or `app_recovery` when the app stopped it because `attn daemon ensure` failed), `machine_restarted`, `exited_unexpectedly`, or `unknown` when there was no previous run on this data folder. `previous_run` is the previous run's subject. attn writes one `bot_memory_change` record for each change of what a bot remembers (`what`: `made`, `changed`, `doubted`, `settled`, `removed` or `restored`; `by`: `bot`, `user` or `agent`; the fact's `version` and its length in `chars`), and one `bot_memory_read` record each time an agent gets facts (`what`: `all` at the start of a conversation and after a compaction, or `newest` when attn gave only those that changed last, `changes` for what somebody else changed since, `asked` when the agent listed them, `searched` when it searched them; how many `facts`, and their length in `chars`). The similar facts that a save answers with leave no record. The subject of both is the hash of the chat, `in_bot_chat` tells the bot's own chat from a routine's, and neither holds a fact or your words. |
| `run` | One record per agent run, from the moment the agent goes working to its stop or to the session's close, when `analytics.enabled` was on for the whole run. An approval wait does not end a run. The record says what started the run (`user`: your words; `supervisor`: a ring that delivered only attention supervisor notices; `ring`: Attn's other input, including a ring that delivered a notice with anything else; `launch`: the launch's initial prompt; `agent`: anything else, such as the agent resuming on its own; words you add while a run works do not change it), its length (`duration_ms`), the state it stopped in, or `closed` when the session closed while the run worked (`ended`), whether the stop opened a turn for you (`opened_turn`), how many approvals it waited on (`approvals`) and the session's harness, model and launch. `usage` is `known` when Attn read the transcript after the run, and the record then carries the run's `tokens` (`input`, `output`, `cache_read`, `cache_write`) and, when the models are priced, `usd`. `usage` is `unavailable` or `incomplete` when Attn could not measure the run. `quiet_stop` is true when a notification started the run and `queue_quiet_notifications` kept its stop out of your queue unless the agent asked, and `turn_requested` says whether the agent ran `attn turn open` during the run and did not withdraw it. `turn_after_stop` says what the queue holds once the run stops: `owed` when it shows the agent, including a turn that was already open, `snoozed` when your snooze will show the agent when it ends, and `none` when it does not show the agent. `user_input_ms` is how long into the run you first typed, and it is absent when you did not. A run of a bot's own chat carries `bot_chat`: how many texts the bot wrote (`texts`), how many of them did not show as messages (`hidden`), and how many it sent with the tool `say` (`sent`). The record's subject is the session's hash, and `at` is the run's end, so the `cli` records of `_hook-tool-use` between `at` minus `duration_ms` and `at` are the run's tool calls. A `supervisor` run names the verdict that sent its notice, the newest when the ring delivered several: `notice_kind` is `wait_check`, `finished_check` or `delegate_check`, `notice_checkpoint` is the verdict's checkpoint, `notice_verdict_at` is the `at` of the verdict's `attention_verdict` record, and `notice_about` is the hash of the session the verdict was about, which is the run's own session except for a dispatcher's notice about its delegate. The stream also holds one `attention_verdict` record for each verdict of the attention supervisor, with the session's hash as its subject and the verdict's time as its `at` (see [Attention verdicts](#attention-verdicts)), one `model_call` record for each model call Attn makes (see [Model calls](#model-calls)), and one `agent_model_call` record for each request an Attnx chat sends to its model (see [Agent model calls](#agent-model-calls)) |
| `vent` | An Attn vent you chose to send |

`seq` counts records within a stream. The server uses it to store each record once.

An outpost records its own usage and sends it to the home, and only the home
uploads. A record from an outpost names that outpost in its stream, as a hash:
`bus_m9c1e04b7aa21`. Records wait on the outpost while the home is unreachable,
and reach the home when it reconnects, unless you turned analytics off, cleared
the record or forgot the install in the meantime. Turning analytics off also
deletes what a connected outpost has not sent yet.

### Process samples

A `process` sample holds the daemon's memory, goroutines, open files and CPU
time, the database size, the bus size and the connected clients, and these
fields, so that memory, and the app's CPU time and frames, can be
compared across builds at a similar workload. The build that took a sample is
the build stored with its record, which an upload batch names.

```json
{"workload":{"sessions":9,"agents":7,"terminals":9,"panes_drawn":4,"desktops":3,"seeds":812},
 "processes":[{"role":"webkit_content","count":2,"resident_bytes":614000000,"footprint_bytes":1137000000,
   "split":{"webkit_malloc_bytes":602000000,"owned_graphics_bytes":398000000,"gigacage_bytes":41000000}},
  {"role":"app","shell":"native","count":1,"resident_bytes":210000000,"footprint_bytes":160000000,
   "performance":{"period_ms":1200000,"cpu_ms":1840,"frames_drawn":3100,"frames_unchanged":12,"frames_skipped":40,
     "frame_ms":{"p50":1.21,"p95":3.4,"p99":7.9,"max":31.5}}}]}
```

| Field | Holds |
|---|---|
| `c_heap_in_use_bytes`, `c_heap_free_bytes` | Linux only: the daemon's C memory, mostly SQLite, that glibc malloc holds in use, and the freed C memory it keeps without returning it to the system |
| `workload.sessions`, `workload.agents` | Sessions the daemon holds, in every profile, and those among them that run a harness rather than a shell |
| `workload.terminals` | Terminals the daemon runs |
| `workload.panes_drawn` | Terminals a connected app is attached to, which are the terminals it draws |
| `workload.desktops`, `workload.seeds` | Desktops, and seeds in any state, in every profile |
| `processes[].role` | `daemon`, `pty_host`, `app`, `webkit_content`, `webkit_gpu`, `webkit_networking`, `chromium_renderer`, `chromium_gpu`, `chromium_network`, `chromium_storage` or `chromium_utility`. The `webkit_*` roles are the WebKit processes the app's browser tiles run, and the `chromium_*` roles the Chromium helpers they run instead when `browser_chromium_enabled` is on. A role with no running process has no entry, so an outpost, which has no app, lists only the first three |
| `processes[].shell` | For `app`, `native` |
| `processes[].count` | How many processes hold the role |
| `processes[].resident_bytes` | Their total resident memory |
| `processes[].footprint_bytes` | Their total physical footprint, as Activity Monitor's Memory column shows it. macOS only |
| `processes[].split` | For `webkit_content` on macOS, the part of that footprint in three of `footprint`'s categories, summed over the processes: `webkit_malloc_bytes` (WebKit malloc), `owned_graphics_bytes` (owned physical footprint, graphics) and `gigacage_bytes` (JS VM Gigacage). Each counts the category's dirty and compressed memory. It is absent when `footprint` could not measure every WebContent process |
| `processes[].performance` | For `app`, what the app measured since the latest of three moments: the daemon last asked, the app connected, or `analytics.enabled` turned on. The app measures nothing while `analytics.enabled` is off. The fields are below. It is absent when the app did not answer within 10 seconds |
| `performance.period_ms` | How long the measurement covers, not counting time the machine slept. It is about 20 minutes, longer when a sample failed and shorter after analytics turned on |
| `performance.cpu_ms` | The CPU time the app's process used, all threads, user and system |
| `performance.frames_drawn` | Frames the main window drew |
| `performance.frames_unchanged` | Frames a timer asked for that showed what was already on screen, so the window drew nothing |
| `performance.frames_skipped` | Frames that were due but not drawn, because the window was covered or minimised, or no drawable came in time |
| `performance.frame_ms` | For the drawn frames, the milliseconds from a frame's start until its commands went to the GPU: `p50`, `p95`, `p99` and `max`. The percentiles are within 1% of the frames' own times. Absent when no frame was drawn |

The app tells the daemon its process id when it connects, and the daemon finds
the WebKit processes of the app's browser tiles from it, and the Chromium
helpers among the app's child processes from their arguments. WebKit processes
of other apps, and of other attn instances, are not counted. On macOS, the kernel
ties the WebKit processes of an app started from a terminal to that terminal, so
that app's sample has an `app` entry and no `webkit_*` entries. The sample reads
the kernel's process tables and, on macOS, runs `/usr/bin/footprint` once for
all WebContent processes, which took 30-50 ms for WebContent of 0.4 to 1.9 GB.
The app answers the daemon's request for its performance on its connection's
thread, so a sample never wakes its window, and it keeps no timer: between
samples an idle app does nothing for analytics. With `analytics.enabled` off,
the sample reads nothing.

Attn redacts records on the `bus`, `app`, `cli`, `sample` and `run` streams before
it stores them:

- Numbers, booleans and nulls are kept.
- A subject (a session, path, pull request or other id) becomes a keyed hash,
  `h:` and 12 hex digits, with a secret that never leaves your machines
  (`<data-dir>/analytics-secret` on the home, which copies it to its outposts over
  the bridge). The same subject always gives the same hash, so records about one thing group together without revealing what the thing is.
- A string becomes its length, `{"s": 24}`, unless Attn classifies its field
  as safe, an id, or an actor. A field whose values
  come from a fixed set, such as a status or a kind, is kept as it is. A field
  that holds an id, such as the session that planted a seed
  (`caused_by_session_id`), becomes the same keyed hash as that id's subject,
  so a record can be joined to the records about the thing it names. A field
  that names who acted, such as who closed a session (`closed_by`), keeps
  `user`, `attn` and `supervisor` as they are and hashes any other actor the
  same way.
- A failed git operation says why it failed without its error text: `failure`
  names the reason from a fixed set, such as `missing_directory`, `timeout` or
  `exited`, and `exit_code` gives git's exit code when git itself exited
  non-zero. The error text becomes its length.
- A session that leaves (`session.unregistered`) says how it ended:
  `state_reason` names why it was in its last state, such as `process_exited`
  or `stuck`, and `terminal_exit.signal` names the signal that ended its
  terminal, such as `killed`.
- A state fact that settles a session's turn (`session.state.changed`) says
  who settled it in `settled_by`. It is `user` when you settled or snoozed
  the turn, answered the agent's ask, or auto-settle settled it. It is `agent`
  when the agent ran `attn turn settle` on a turn it opened with
  `attn turn open`. It is `attn` when a notification started a run while you
  owed the agent a turn, and `queue_quiet_notifications` handed the turn back
  to the agent. Other state facts carry no `settled_by`.
- `setting.changed` names the setting in plain text, because setting names come
  from a fixed set. A setting whose name carries a value, such as
  `new_session_destination_<repository>`, is named by that pattern, never by
  its concrete name.
- Session facts carry the harness, how the session was launched (user,
  delegation, automation, crew, chief), its state and two model fields.
  `model` is the model of the session's main loop, as the harness reports it,
  such as `claude-opus-5-5`: the model with the most tokens in the session's
  own transcript. Subagents never choose it. It is absent until the main loop
  reports usage. `model_requested` is the
  exact model attn launched the session with, such as `claude-opus-5-6`. It is
  absent when attn could not tell. Repository facts carry three booleans: has an `AGENTS.md`, is a
  worktree, has a remote. Names and paths never leave the machine.

An agent files each vent as one of two kinds. An Attn vent is about Attn itself:
its commands, its instructions, or how it works inside the harness. A tool vent
is about the agent's other tools: a skill, another CLI or MCP server, the
harness's own permissions and approval review. Agents learn about tool vents
only when `analytics.tool_vents` was on when their session launched. Only Attn
vents can be sent. Press `s` on a vent to file it under the other kind. Filing a
queued vent under tools takes the vent out of the queue, and a sent vent stays
an Attn vent.

A vent record contains the whole vent, because a vent without its text has
no content:

```json
{"stream":"vent","seq":4,"name":"vent","at":"2026-10-24T14:02:11Z",
 "props":{"text":"...","harness":"claude","harness_version":"2.1.3","model":"claude-opus-5-5",
          "model_requested":"claude-opus-5-5","turn":"...","experimental":["chat_agents_enabled"],"build":{...}}}
```

The session title, machine, repository, worktree, stake seed and transcript
stay on the machine. **Settings → Analytics** lists a vent record only in the
profile the vent belongs to.

### Attention verdicts

An `attention_verdict` record measures the attention supervisor, which judges
whether a stopped or waiting agent needs you. With `attention_supervisor` off,
only its rules decide: Attn makes no model call, and a verdict opens no turn,
sends no notice and changes nothing you see.

The supervisor judges an agent at a checkpoint: 15 minutes after a stop that
opened no turn, when something that could wake the agent changes, 20 minutes,
60 minutes and 4 hours after the agent's last model request or finished tool
while a background task runs or, in Claude Code, while it works, and when the
daemon starts. A background wait keeps counting from where it began, not from
the agent's answers to the supervisor's notices, and none of these 20-minute,
60-minute or 4-hour checkpoints falls in the 5 minutes after the daemon starts.
Its rules decide first. With `attention_supervisor` on and no rule deciding,
while the home's [brout document](using-brout.md) has a routing entry, Attn
asks its models, in order, through brout, and gives them 5 seconds in all to
answer. When none gives an answer, or the routing list is empty, Attn makes one call to the `standard` tier model of
the session's harness or, for a harness that does not answer model calls,
of Claude Code, on your harness account. Each call sends what Attn knows of the
agent at that moment and at most 4,000 characters of its last message, to
the routing models' providers or to your harness's model provider. Attn
writes the record once it knows what you did next: when you start a run of the
agent, when you settle its turn, when its session closes, or 30 minutes after
the verdict:

- `checkpoint` is `stop`, `fact_change`, `elapsed_20m`, `elapsed_60m`,
  `elapsed_4h` or `daemon_start`.
- `verdict` is `open`, `quiet` or `finished`.
- `decider` is `rule:` and the rule's name, `brout/` and the provider and
  model that answered, `headless/` and the model's name, or `none` when no rule decided and
  no model did, because `attention_supervisor` is off or no model gave an
  answer. The verdict is then `quiet`.
- `label`, for an open or finished verdict, is the two words that say why:
  `unread report`, `asks you`, `nothing wakes it`, `stuck wait` or
  `finished`.
- `failure` says why no model decided: `supervisor_off` when
  `attention_supervisor` is off, or, when the headless model gave no answer,
  `headless_tasks_off`, `harness` or `unusable_answer`.
- `fallback` says why no routing model gave an answer, when Attn asked them
  and then fell back to the headless call: `unavailable` when a model could
  not be reached, refused the key or did not answer within the 5 seconds,
  `rejected` when it refused the request, and `unusable_answer` when its answer named no
  verdict Attn offered.
- `latency_ms` is how long the models took to answer, including a routing
  model's call that fell back, and 0 when no model was asked.
- `follow_up` says what you did in the 30 minutes after the verdict: `typed`
  when you started a run of the agent, `settled` when you settled its turn
  without typing, `closed` when its session closed, and `nothing` otherwise.
- `tokens_in`, `tokens_out`, `usd` and `usd_source` are what the verdict's
  model calls cost together, a routing model's call that fell back included, as
  [Model calls](#model-calls) defines them. They are absent when no model was
  asked. A call that reported no tokens and no cost, such as a routing model's
  call that could not connect, adds nothing.

The facts, the message and the model's reason stay out of the record. They stay
on your machine in the decision log, which `attn debug attention` reads.

### Model calls

A `model_call` record measures one request Attn sends to a model outside an
agent session, the same call `attn model log` lists. Its subject is the hash
of the session the call was about, and it has none for a paired program's
call. Its `at` is when the call arrived. An outpost sends its calls to the
home, and the home records each once.

- `task` says who made the call: `classifier`, `session-title`,
  `session-activity`, `attention-supervisor`, `session-instructions`,
  `editor-refine` or `paired-sender`.
- `harness` and `model` name what answered: a harness such as `claude` or
  `codex`, or `brout` for a model brout routes to.
- `tokens_in` and `tokens_out` are the tokens the harness reported, 0 when it
  reported none.
- `usd` is the call's cost, and `usd_source` says where it comes from:
  `reported` by the harness, `priced` by Attn from the tokens and the price it
  knows for the model, or `unpriced`, when `usd` is absent.
- `outcome` is `answered`, `failed`, `limit` when the call passed its time
  limit, or `stopped` when its caller stopped it.
- `took_ms` is the call's length, and `model_ms` the model's own part of it,
  absent when the harness did not report it.
- `sender` and `purpose`, on a paired program's call, are hashes of the
  program's name and of the purpose it gave, so calls group by them without
  their names.

### Agent model calls

An `agent_model_call` record measures one request that an agent sent to its
model inside a run. Only Attnx tells Attn about them. A `run` record of an
Attnx chat has no tokens and no cost, so these records are where they show. The
subject is the session's hash, `at` is when the call ended, and nothing said in
the chat is in the record.

- `harness` is `attnx`, and `model` is the provider and the model, such as
  `openai/gpt-6-luna`.
- `attempt` counts from 1 for each answer that the run needs. A 2 is the first
  try again.
- `outcome` is `answered` or `failed`.
- `duration_ms` is the call's length, and `first_token_ms` how long the first
  piece of the answer took, absent when none came.
- `tokens` holds `input`, `output`, `cache_read` and `cache_write`.
- `usd` is the call's cost. Attn uses your `session_cost.price.<model>` first,
  then the provider's list price, its reported charge, or Attn's price table,
  in that order. Without a price, `usd` is absent.
- `provider_usd` is the charge the provider reported, even when it was zero.
  A call on a plan can have a list price and a charge of zero.
- `payer` is `key`, `plan`, `go`, `go-plus`, `balance`, `byok`, `free` or
  `other`. Attn leaves out the charge or the payer when the agent omits it.

## What stays out: crash files

When the app crashes, it writes the error message, the place in its code and a
backtrace to a `crash-` file on your machine, in the folder that `attn debug ls`
names. The message can quote a bit of the text Attn was handling. A `survived-`
file holds an error the app kept running after. Attn keeps the last 10 crashes
and never records these files in the outbox or sends them, whatever the settings above say.

## What is sent

While sharing is on, Attn uploads to `https://attn-telemetry.caketroll.cloud`
every 5 minutes, and once right away when you turn sharing on. Only the default
instance on the default data folder uploads there. Any other instance uploads
to `http://127.0.0.1:1`, where nothing listens, unless its daemon starts with
`ATTN_ANALYTICS_INGEST_URL` naming another service. The Share row in
**Settings → Analytics** shows where uploads go. Each upload is one batch of at
most 5,000 unsent records, oldest first, all recorded by the same build. The
batch starts with the details of that build and of the app connected when the
records were written, so records written before an upgrade keep the build that
wrote them. `dirty` is true when the source the build ships differs from its
commit; changes only to tests, scripts or docs the build does not embed leave
it false:

```json
{"build":{"version":"0.42.1","commit":"a3f9e1c","channel":"release","build_time":"...","fingerprint":"...",
          "protocol":"18b5be9e8339","os":"darwin","arch":"arm64","dirty":false,
          "app_version":"0.42.1","app_channel":"homebrew"}}
```

The busiest minute measured on a real install held 882 facts, so five minutes
hold at most 4,410 and one scheduled batch carries them. Records written by
another build, such as after an upgrade or once the app connects, go in the next
upload. One batch is half the service's limit of 10,000 records a minute, so scheduled uploads never reach it,
even while catching up after time offline. When you turn sharing on, Attn uploads right
away, outside the schedule. If you turn sharing on several times within a minute
while a backlog waits, the uploads can reach the limit, and Attn then waits for the retry delay that the refusal names.

The first upload registers the install and keeps the install's token in
`<data-dir>/analytics-token`. The token identifies the install, not you. The
server also keeps a keyed hash of the address each batch came from, never the
address.

When the service refuses a batch, the records stay and **Settings → Analytics**
shows the refusal with the limit, the limit's value and the value the batch
would have reached. Attn waits for the retry delay that the refusal names before it tries again.

## Keeping and deleting

Attn deletes records from the local outbox 7 days after it writes them. One
exception: while sharing is on, a record not yet sent stays up to 30 days, so
Attn can still upload it. Attn deletes vents that you dismiss, or that their agent withdraws,
after 30 days.

After Attn has sent something, **Settings → Analytics** offers **Forget this
install** when you turn sharing off. **Forget this install** deletes what the
server holds, then starts a new install with a new install id, token and subject
secret. When Attn cannot reach the service, nothing changes and **Settings →
Analytics** reports the failure. When the file with the install's token
(`analytics-token` in Attn's data folder) is damaged, Attn cannot tell the service
which install to delete: **Forget this install** then starts a new install, and
what the server holds stays there. An outpost drops what it holds when it hears of
the forget, and the home refuses those records until then. **Clear the local
record** deletes the outbox on the home and each outpost, and dismissed vents. An
outpost that is unreachable clears when it reconnects, and the home refuses what
it held.

## Event bus

**Settings → Event bus** (and `attn bus status` in a terminal) inspects the
daemon's durable event log: event count, size on disk, sequence range, oldest
event age, and retention window (30 days by default, overridable with
`ATTN_BUS_RETENTION`).

- **Producers:** lists each fact class writing to the log with its event count,
  share, distinct subjects, and hourly rates over the recent and baseline
  windows. Far fewer subjects than events shows repeated updates on the same
  entities, which can point to a noisy producer republishing the same state.
  Quiet producers (under 0.5% of the log) stay collapsed until you expand them.
- **Consumers:** lists each durable consumer's cursor, lag, and oldest unread
  event age. The lowest enabled consumer holds the **Retention floor**, so
  trimming stops at its cursor. If a consumer pins the log past the alarm window
  (`ATTN_BUS_PIN_ALARM_AGE`), Attn marks it **Pinning** with the pinned size and
  raises a warning notification. When no durable consumers are registered, every
  subscriber is ephemeral and nothing pins retention.
- **Disable and enable:** **Disable** (or `attn bus disable <consumer>`) stops
  delivery and releases retention, letting the log trim past that consumer's
  cursor. **Enable** (or `attn bus enable <consumer>`) resumes from the saved
  cursor if those events are still in the log. Run `attn bus trim` to run a
  retention pass immediately instead of waiting for the hourly tick.
