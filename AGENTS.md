# attn

Always read [docs/internal/glossary.md](docs/internal/glossary.md) to understand
and change attn internals. It is attn's domain model.

attn stands for Attention: an interface friendly to both human and agent brains,
built as a harness augmenter. What it does today, and what each part asks of you
as a maintainer:

- Durability. App, daemon, and machine restarts bring every session and terminal
  back.
- Bring your own harness. attn wraps Claude Code and Codex as they are;
  the user gets each harness's native experience and can use the bare CLI
  at any time. Users can add new harnesses with plugins.
- The queue mode sorts agents into "waiting for you" or "busy" and moves the
  user to the next one after every prompt. State classification and turn
  accounting exist to serve this.
- Linux. The daemon and CLI run on a Linux box, which is why `cmd/attnd` and
  `internal/**` build on Linux.
- The Garden is the work tracker. Agents plant, tend and harvest seeds. A seed
  is the unit of work agents hand off and work on, and the Garden keeps them
  organized.
- Visible orchestration. Delegations are full sessions the user can open and
  steer, from any harness to any harness, and agents can message each other.
- Crew members are permanent agents with charters; the Chief is one.
- Automations start a steerable agent on a schedule or an event.
- Annotations. The user selects text in a live terminal or in a natively
  rendered markdown file, comments on it, and sends the batch to a session as
  one message.

The app is the native Rust app on Rune in `native/`. It ships for macOS only
for now. On Linux it builds from source and runs on X11, as CI's scenarios run
it under Xvfb, and a released Linux app is later work. The daemon runs on
Linux, so daemon code stays portable.

## What makes attn special?

attn is Victor's most loved and most used piece of software. It is not widely
used, by design (Victor doesn't want to carry a large user base) but the few
people who run it matter to him. Maintain and iterate on it like something
loved.

The things we can never compromise on: frictionless experience, keyboard
friendliness, and performance. They go hand in hand. And attn runs all day,
every day: memory that creeps or CPU burned while idle is a defect.

## Note from Victor

I love ambitious ideas and strive for simple, elegant systems. Refactoring first
so a new feature weaves in gracefully is the norm here, not an exception to
argue for. I work iteratively, crafting boutique software, not IKEA software.
Nothing wrong with IKEA; it just doesn't spark passion in me.

## You are probably running inside attn

- Never kill by name, pattern, or worktree path. Kill only a PID you captured
  when you started the process, or the owner of a port or socket once you have
  confirmed its working directory.
- Production ~/.attn's files are read-only to you. Copy data out; never run a
  test daemon against them, open the database or files read-write, or clean
  them.
- The attn CLI talking to the production daemon over its socket is normal use,
  not a write to those files. Run it freely, writes included: seed notes, check
  reports, attachments, harvests, asks, messages and delegations.
- Inside a session, only the binary its daemon runs from may start or replace a
  daemon on that home. Select an instance to test any other build. An inherited
  `ATTN_DB_PATH` or `ATTN_SOCKET_PATH` beats `ATTN_DATA_DIR`, so a bare
  `ATTN_DATA_DIR` is refused there. `env -i` with no instance gets past this
  check, so never start a daemon that way.
  [Instances](docs/internal/instances.md#starting-a-daemon-from-inside-a-session)
  has the rule.
- Open, drive, screenshot and record Mac app windows in a macOS VM with
  `scripts/vm`, not on the user's screen, and run `scripts/vm down` when you are
  done. [macOS VM](docs/internal/macos-vm.md) says how, and which work still
  runs on the host.
- You may build, install, launch and restart non-production instances without
  asking. Production `make`, `make install`, and `make install-daemon` need
  Victor's explicit approval.
- Never redirect `HOME` or resolve test config paths to production `~/.attn`.
  Use the [test isolation rules](#test-safety) when adding or changing tests
  that reach config paths.
- `.githooks/prepare-commit-msg` adds an `Attn-Session:` trailer and one
  `Attn-Seed:` per seed the session works on to commits made inside attn.
  Where it does not run, add them from `attn presence --session-id` and
  `--seed-ids`; outside attn, leave them out.

## Working rules

Before introducing a wrapper, interface, configuration option, fallback, cache,
or coordination layer, name the current requirement it serves. Search existing
code and platform capabilities first. If the justification is hypothetical
future flexibility, leave it out. Add an abstraction only when it removes
complexity from today's code; moving complexity behind a new name does not
count. Preserve the full requested behavior.

attn never determines whether the composer holds text, and no behavior depends
on it. Over a PTY attn can't reliably tell whether the user cleared the
composer. With the Claude mod attn could read it, but holding things back still
makes no sense, because the user is in front of the agent and triggering the
behavior: asking an agent to close and then starting to annotate does not hold
the close, and submitting an annotation with something else in the composer
submits it. Detecting activity, meaning when the user last typed, is fine.

During design and review, ask: what could we remove from this design and still
satisfy the full requirement?

Before you add a lock, retry, or other race guard, ask why the two operations
collide at all. Name what the user must see happen, and check whether the
operations even need to touch the same thing. A race in existing code, a test,
or a review comment doesn't prove you need a guard.

Usually the cause is shared state that doesn't need to be shared, a write that
overwrites the whole object with stale data, a read with side effects, or one
user action spread across several callers. Remove the cause instead of adding a
guard. When that changes behavior, agree on the intended behavior with the user
first.

Judge simplification across the whole system: fewer states, failure paths, and
responsibilities to keep consistent. Moving complexity behind a helper does not
count.

- The daemon owns application state; the app owns rendering.
- Follow [the database migration rules](docs/internal/db-migrations.md) for
  schema changes.
- Diagnose before fixing. If the cause is unknown, propose instrumentation.
- Do not commit spikes.
- Land a riskier change, such as a new harness integration or PTY runtime,
  first behind an experimental setting that is off by default, as the shared
  PTY host did. Declare it with `feature(...)` in `internal/setting`: it then has
  one value, decided at the home, and a row in Settings → Experimental.
- Do not add explanatory code comments. Express intent through function and
  variable names and code structure. Rewrite code that needs a comment to be
  understood.
- Align with the user before adding a bus fact or changing an existing fact's
  name, subject, payload, semantics, or compatibility behavior. An optional
  field on a WebSocket message needs no alignment.
- Product prompts address the user, never "Victor". Distinguish the agent
  changing attn from the agents it runs.

## Trunk-based development

This repository lands on `main` with `land`, with no pull request.
Before you land a change, run `land guide` and follow it.

The `land-on-main` skill (`.agents/skills/land-on-main`) holds attn's
additions to `land guide` (seed direction, reviewer model table, `drive-attn`
cleanup, Linux scenarios, and seed check reports).

- Your work ends when `land` pushes.
- An Orchestrator reviews its Builders after landing. Corrections are new
  landings.

## PR posture

### Reviewer & author

- Report only P0 and P1 issues. Leave out P2 and lower.
- Look for extra machinery, not just bugs. For each new layer, option,
  fallback, or copy of state, ask which current requirement needs it. If none
  does, say what to remove, what replaces it, and why behavior stays the same.
  Fewer lines on their own are not a reason.
- Ask for a test, validation, or fallback only when you can name the
  requirement or [testing promise](docs/internal/testing.md) it protects. Inputs
  that cannot happen don't count, and neither does a unit test for behavior a
  wire test already covers.

### Author

- Codex reviews every PR as `chatgpt-codex-connector[bot]`. It reviews each push
  on its own. A 👍 reaction on the PR means Codex approved it with no feedback.
  A 👀 reaction means Codex is reviewing.
- Read reviews, inline comments, review threads with `isResolved`, and PR
  reactions through the API (GraphQL for threads). `gh pr view` misses reactions
  and thread state.
- Reply on the thread with what changed, and resolve it. When no change is
  needed, reply with the reason.
- Use `attn pr watch <url> --mode codex` after pushing a PR to wait for
  CI/review. Do not loop for updates.
- When addressing comments, avoid patchwork fixes. Understand the root cause of
  the issue the reviewer raised, and fix that cause across the system, by
  refactoring if necessary.

## Commands and verification

- `./scripts/test-go.sh --packages -run TestName ./pkg`: Targeted Go tests
- `cd native && cargo test -p attn-app --test wire`: The app's wire tests
  (`cargo test` alone runs the whole native workspace)
- `make check-mobile`: The phone app's format, lint, type check and tests
- `land`: Rebase onto `origin/main` (auto-regenerating protocol and prompt
  conflicts through `scripts/land-resolve.sh`), run `scripts/land-gate.sh`, and
  push `main` with `refs/landings/<head>`. The gate runs on Linux (on CI or the
  clone's landing runner) each catalog scenario the landing adds or changes and,
  when it changes product code, each scenario listed by a feature file it
  changes; on the landing host it runs fast compile, typecheck, lint,
  generated-file and script checks, the landing tests, and the wire test files
  the landing changes acting as Linux. The landing tests are the
  `scripts/landing-tests` groups the changed paths match, the tests the change
  touches, and every test that failed on `main` in a lane the landing runs it
  in and has since passed there, until it has passed on 30 later `main`
  commits. `ATTN_LAND_BASELINE=1 land` runs the baseline groups alone
- `make test`: Full Go suite (`make test-v` verbose, `make test-watch` on file
  changes), for CI or diagnosing a suite-wide failure
- `make test-native`: Every test of the native workspace; `make check-native`
  runs its formatting, `cargo check`, clippy and the UI budget
- `make test-scripts`: Shell script tests
- `make lint`: Overall linter; `make lint-js` lints the SDK, the prompt editor
  and the harness scripts alone
- `pnpm --dir website dev`: Runs the website; `pnpm --dir website verify` checks
  the landing page, the guide placeholder and the About page in a build, or on a
  running server with `--url <base>`

Before landing or reporting done, run targeted tests for what you changed and
check the affected surface. Do not run `make test`, `make lint`, or another
full suite locally: `land`'s gate (`scripts/land-gate.sh`) runs every native
test for a change under `native/`, and CI on `main` runs the full suites after
landing.

`make test` skips the Go suite when only `docs/` (except `docs/guide`'s Go code
and the pages it embeds) and root Markdown changed since
`origin/main`; `FORCE=1` runs it and `DIFF_BASE=<ref>` compares against another
branch.

When diagnosing a failure that needs the whole `internal/daemon` package,
use `make test`, which shards it;
a plain `go test ./internal/daemon` takes about 11 minutes on a busy Mac, past
`go test`'s default 10-minute `-timeout`. Targeted `go test -run` runs need no
sharding. Never filter `go test` output with `grep` or `tail`: a timeout's
panic names the running test, and a filter hides it.

Before reporting a change done, run it on the surface it touches and show the
output: the CLI, the daemon over `wsctl`, a non-production instance, the app.
A green build or test run is not that evidence, and a check you could not run
is inconclusive, not a pass. When the work is not trivial, write the script
that does it or proves it, so a reviewer reruns it instead of trusting a
summary.

When you change rendering, make sure nothing repaints continuously.

## Writing tests

Follow [Testing](docs/internal/testing.md). In short:

- Commit tests that guard a promise attn makes: behavior that users, the agents
  attn runs, clients, or later versions rely on. Check your own work by running
  it; keep scratch tests out of commits.
- A committed test depends only on promises, never on internals. When a promise
  cannot be reached that way, extend the harness.
- Kinds of test, by where they enter:
  - Wire: one side of the protocol. A real daemon driven as a protocol client,
    or the real app driven as the daemon. The default.
  - Stack: real processes together, entered through the CLI, the protocol, or a
    browser page. For restarts, reconnects, signals, and Linux paths.
  - Scenario: the packaged app driven by native input, judged by the screen. For
    pixels, focus, and keyboard or pointer behavior.
  - Kernel: one function with a written specification. Only for specified logic
    with large input spaces, as tables, corpora, or properties.
- When a behavior-preserving change breaks a test, delete or replace the test;
  do not repair it.
- Do not test script helpers or test helpers, copy production code into tests,
  assert only on your own fakes, or test compile-time guarantees.

## Test safety

- Never resolve test config paths to production `~/.attn`; never redirect
  `HOME`.
- A package whose tests reach config paths needs a `TestMain` that creates a
  temp dir and calls `config.ScopeTestEnvironment(dir)` before `m.Run()`.
  `ScopeTestEnvironment` sets `ATTN_DATA_DIR`
  and clears inherited DB/socket/config/plugin overrides and the caller's
  terminal and session. Raw `os.Setenv` is
  insufficient. Missing `ATTN_DATA_DIR` intentionally panics under `go test`.
  `testworld.Main(m)` does this for packages that run wire or stack worlds.
- For per-test isolation, use `t.Setenv("ATTN_DATA_DIR", t.TempDir())`.
- Use `synctest.Test` for elapsed-time or never-happens assertions; no
  sleeps/polls.
- Use `pgregory.net/rapid` for invariants over large inputs; commit failure
  seeds.
- Simulate network failures by wrapping the client's `net.Conn` inside a
  `synctest` bubble.

## Ownership

- Every terminal runs in the shared host (`pty-host`). On a machine with no
  usable host, a new terminal fails to start. attn no longer lists a terminal
  that an older build started in a dedicated worker, and leaves its worker
  running.
- `internal/store` owns SQLite/cache; `internal/attention` owns turn predicates.
  Derive `turn_owed` from persisted opened/settled timestamps.
- `internal/jobs` owns background duties and most periodic ticks. The PR poll,
  the GitHub hosts refresh, the branch monitor, and the database backup run in
  `d.every` loops instead. `internal/supervise` owns long-lived daemon children.
- Goroutines and timers in `internal/daemon` start through `d.life`
  (`lifetime.go`). `goTransport` is only for peer I/O.
- Recent-file stat probes and brout keychain reads are the exceptions:
  filesystem stat and OS keychain calls cannot be cancelled, so their workers
  may outlive requests and shutdown. Workers receive copied inputs and only
  send to a buffered answer channel; the lifetime-owned handler alone changes
  daemon state (forgetting unanswered stat paths after 500ms, and dropping
  superseded brout reads by generation).
- A production stop does not drain. `attn daemon` has no signal handler, so the
  SIGTERM from `attn daemon stop` ends the process at once, and a process still
  alive after 5 s gets SIGKILL. Do not rely on work finishing at a stop: a write
  that follows an outside effect can be lost. Seed `s-26nm2z` decides whether
  production stops should drain.
- `Daemon.stop` runs only in in-process tests and after a failed start. It waits
  for running jobs and lifetime work, without cancelling them, before closing Git
  or shutting down PTYs. Handler and Git deadlines still apply. Shutdown does not
  fence or cancel their results.
- Everything belongs to one profile for life. attn treats anything in another
  profile as if it doesn't exist: for example, /resume of that profile's
  conversation opens a new session here.
- Crew state has three owners. Files in the member home own the charter and the
  letters. The `core/crew` document owns launch settings, the home's path, and
  the session binding. The `crew_members` table owns name, profile, retired, and
  chief. At start, the daemon imports only homes it does not know, so editing a
  known member's files changes neither record. A home sits under this instance's
  crew root until `attn crew move-home` or `attn crew set --home` moves it. Each
  member has at most one active session binding (`internal/daemon/crew.go`).
- `internal/docstore` compiles SQL; `internal/store/documents.go` executes it.
  SQL identifiers come from integers or validated field names, never caller
  text.

## Protocol

For command/event/message-shape changes:

Edit `internal/protocol/schema/main.tsp`; run `make generate-types` and commit
the generated files. This also writes the protocol schema hash into
`internal/protocol/protocol_version.go`.
`make check-types` checks that all generated files are current.

Never hand-edit `internal/protocol/generated.go`, `cli/protocol/src/generated.rs`,
`cli/protocol/src/go_values.rs`, or `cli/testdata/`. The last two come from
`cmd/cligen`, which reads Go constants, settings and prompts the CLI uses, so
changing one of those also needs `make generate-types`. `cmd/viewgen` writes
`internal/protocol/schema/view.tsp`, `cli/protocol/src/view_parts.rs`, and
`internal/viewlang/reference.md` from the view language's catalog
(`internal/viewlang/AGENTS.md`). Edit the catalog, not those files.

The catalog in `internal/catalog/content/*.yaml` defines each command once, and
every top-level CLI command is in it: the CLI refuses a name the catalog does
not hold. `cmd/cligen` generates from it the CLI's top-level table and `attn
--help` list (`cli/attn/src/commands/top_level_generated.rs`), each family's CLI
help and parse table (`cli/attn/src/commands/<family>/help_generated.rs` and
`table_generated.rs`), each command's arguments
(`internal/command/args_generated.go`), the machine each command runs on
(`internal/protocol/commands_generated.go`) and the garden reference
(`internal/prompts/content/skills/attn/references/garden.md`), and refuses an
entry the command layer runs without `runs` or `grant`, and an offered entry
without `effect`.

A command's `effect` is the strongest effect any of its calls can have. `read`
changes nothing but the caller's own read position and state that reading is
meant to settle, as `agent inbox` ends a wait, and hands out no credential.
`record` adds to the work record, replaces what the caller recorded for its own
work, such as a seed's pulse, or speaks to the user or to an agent the caller
works with, which may wake that agent; it deletes nothing else, closes nothing
and changes no setting. `vent` is a record although a setting the user turned
on can upload it. `act` is everything else, and the choice when in doubt. A
`read` also answers a terminal that shows no session, in that terminal's
profile, unless it sets `needs_session`.

A `record` or `act` command may list in `receipt` the paths of its result that
its tool answers with, such as `seed.id`; the CLI, `--json` and the tools that
only read answer whole. A command may name in `picture` its result's field
that holds a file the command wrote on the caller's machine, such as `file`;
a tool's answer then carries that file as an image when the caller's harness
states `Facts.ToolImages`. A command that is not
offered as a tool says `offered: false` and its `reason`; `not-offered.yaml`
holds the ones the CLI runs outside the command layer. Edit the catalog, not
those files, then run `make generate-types`. The CLI sends a catalog command as
`run_command`, and `internal/command` runs it with the handler the daemon gives
it (`internal/daemon/commands_seed.go`, `internal/reading`). A
`runs_without_daemon` command also answers when the CLI cannot reach a daemon:
the CLI then runs it in `attnd _run-command` through the same handler. When the
garden reference changes, copy it into `attn_skill/references/garden.md` in
`internal/prompttest/testdata/agent-delivery.json`, which
`TestLegacyPromptCompatibility` in `internal/harness/builtin` compares.

## Event bus

- Publish entity ids as fact subjects; omit byte streams.
- Only projections send wire traffic. The exceptions are per-watcher
  filesystem change bursts, tile content sent to its subscribers, and
  request/reply to one app client.
- Projections only write to the wire. A state change or nested publish inside
  a projection can deadlock.
- Bulk ephemeral changes collect `[]bus.Event` and call `d.publishFacts` once;
  persistent mutations commit their facts in the same SQLite transaction and
  call `d.announceCommitted()`.
- Durable handlers must be idempotent; unregister consumers when their owner is
  removed.
- Enabled durable consumers pin retention. Disabled consumers release it. Pin
  alarms never discard unread facts.
- Inspect with `attn bus status`; control delivery with
  `attn bus disable|enable`. Tests can shorten `ATTN_BUS_RETENTION` and
  `ATTN_BUS_PIN_ALARM_AGE`.

## Native VT library

- Keep `internal/ghosttyvt` build tags, cgo tuples,
  `scripts/lib/libghostty-vt.sh`, and Makefile platforms aligned: darwin/arm64,
  linux/amd64+arm64.
- `ghostty-vt.pin` must match upstream's rolling `tip` build (the wasm source).
  Run `make publish-ghostty-vt-wasm`, then `make publish-native-vt`; commit both
  locks.
- On a pin bump, verify `abi.layout.test.ts` and check measured limits in
  `internal/pty/wirefeed.go`.

## Documentation

Docs for users live in `docs/guide/`. Internal docs (`docs/internal/` and
scoped `AGENTS.md` files) exist for agents, not humans: they hold external
facts, domain vocabulary, silent traps, and non-obvious entry points. Keep the
glossary to short definitions.

Do not write implementation notes or code mirrors anywhere. The code must
explain how it works; put measurement receipts as short comments on constants,
test-helper APIs in Go or Rust doc comments, and script flags in `--help`. Put
subsystem-local rules in a short `AGENTS.md` beside the code rather than adding
to `docs/internal/`.

Edit text as a whole. Before you change a doc, skill, prompt or CLI help, read
all of it and the other places that cover the same subject. Decide what to
keep, rewrite, merge or remove before you add anything, so the result reads as
one text. Write it as [Technical writing](internal/prompts/content/skills/attn-workflow/references/technical-writing.md) says.

## Task-specific guidance

Before you change or work on one of these subjects, read the doc or skill its
entry names:

- Database schema or migrations => docs/internal/db-migrations.md
- Tests, before writing, changing, or deleting them => the write-test skill
  (.agents/skills/write-test) and docs/internal/testing.md
- Test runners, their receipts, or `scripts/test-history` =>
  docs/internal/test-history.md
- Harness contract, adapters, optional parts, approved leaks, or adding a
  harness => docs/internal/harness-contract.md
- How a harness behaves, before relying on it => docs/internal/harnesses.md and
  the file it names for that harness; check new claims in the harness's source
  or with a probe and record them in that file
- Agent-facing content in `internal/prompts/content/**`, its Go definitions, or
  CLI help => docs/internal/prompt-authoring.md
- Landing a change => run `land guide`, plus the land-on-main skill
  (.agents/skills/land-on-main) for attn's additions
- Review on main or a red main => `.agents/skills/review-main` or
  `.agents/skills/sheriff`
- Release notes, releases, or hotfixes => docs/internal/making-a-release.md
- The phone app, its TestFlight and App Distribution builds =>
  mobile/app/AGENTS.md
- Installing, launching, or cleaning instances => docs/internal/instances.md
- Checking a change live through every way into a feature => the drive-attn
  skill (.agents/skills/drive-attn) and its feature map
- The app in `native/`: workspace, UI rules, screenshot tour or automation =>
  docs/internal/native-app.md
- Packaged-app scenarios or recording/publishing evidence =>
  app/scripts/real-app-harness/AGENTS.md
- CPU, memory, or benchmarks => docs/internal/perf-testing.md
- Shared Rust PTY host => pty-host/AGENTS.md
- The Rune fork, its patches or the app's pin => docs/internal/rune-fork.md
- The Cloud Relay's wire contract or its conformance suite =>
  docs/internal/cloud-relay-contract.md
- The analytics ingest service (`cmd/attn-ingest`) =>
  docs/internal/attn-ingest.md
- What analytics records and sends, or the upload =>
  docs/guide/reference/telemetry.md

## Diagnostics

- Daemon: `<data-dir>/daemon.log`, or
  `attn debug daemon-log --since 10m --grep PATTERN`.
- Shared PTY host: `<data-dir>/pty-hosts/<daemon-instance>/log/host.log`.
- `attn debug incidents|diagnostics|input`: the app's terminal logs;
  `attn debug ls` lists them.
- `attn state explain <session>`: why a session has its state, claim by claim.
- `attn bus status`: event-log consumers, lag, and retention.
- `go run ./scripts/wsctl`: drives a non-production daemon over WebSocket
  (sessions, input, screen).
- `attn db restore`: restores the database from a rotating backup while the
  daemon is stopped.
- Daemon code uses `d.logf(...)` or injected `LogFunc`; background stderr is
  lost.
- To debug an isolated daemon, quit its app, then
  `DEBUG=debug attn daemon ensure`.
- Restarting the app or daemon has no impact on the underlying agents.
