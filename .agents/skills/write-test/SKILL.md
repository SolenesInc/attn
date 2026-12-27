---
name: write-test
description: Use when writing, changing or deleting a test in attn, including a regression test for a bug and a fix for a failing or flaky test.
---

# Write a test

A committed test guards a promise attn makes, enters where its kind enters
and fakes only what that kind may fake. `docs/internal/testing.md` is the
strategy. This skill points you at the part of the strategy you need, and
lists the habits that most often break the strategy.

## Decide

- Name the promise, who relies on it, and why a failure would be silent or
  lasting (`docs/internal/testing.md`). When the change risks neither, check it
  by running it and commit no test.
- When the compiler can prove the promise, give it a type and no test: a
  `match` that names every variant when each must be handled, a
  `const _: () = assert!(…)` for a rule about a fixed table, or a type that
  cannot hold the wrong id, state or value inside the daemon. A type proves
  nothing about what arrives over the protocol or CLI, what is already stored,
  or what a crash or restart leaves, so those keep their tests. When you change
  code whose test the compiler can replace this way, replace the test, and name
  in the commit message what proves the promise now.
- Pick the kind: the first in "Kinds of test" (`docs/internal/testing.md`) that
  can observe the behavior. Prefer a structural lint over per-instance tests
  when a rule can be checked statically.
- Search the suite for a test of the same promise through the same entry:
  the same command, event, CLI verb or world helper. Extend that test
  instead of adding another. When that is a Go test of the daemon, port it to
  Rust, as `docs/internal/testing.md` says.
- When the harness cannot reach or observe the promise, extend the harness with
  something outside attn: an agent, the user, the clock, the network. For a
  promise about a moment between two steps of one action, use a pause or
  crash point, as Internals describes.

## Read

Read `docs/internal/testing.md`, and inspect the harness package for your kind
(doc comments and neighboring tests are the API reference):

| Kind | Harness |
|---|---|
| Daemon wire and stack, for each new test | `rust/attn-testworld/src/`, `rust/attn-testworld/tests/wire/`, `internal/fakeagent/` for what an agent does, and "Tests of the daemon are written in Rust" in `docs/internal/testing.md` |
| Daemon wire, the Go tests not ported yet | `internal/daemon/world_test.go`, `internal/testworld/`, `internal/fakeagent/`, `internal/daemon/AGENTS.md` |
| App wire | `native/crates/attn-testkit/` |
| CLI stack, the Go tests not ported yet | `internal/testworld/` (`Stack`), `cmd/attnd/` |
| Scenario | `app/scripts/real-app-harness/AGENTS.md` |

## Gotchas

Each is a habit that works elsewhere and breaks a promise-only test here. One
that names Go code, such as `w`, `s`, `testworld` or `newWorld`, is about the Go
harness. The doc comments of the Rust kit say what holds there.

### Harness traps

- **Typing or delivering to a new agent too early.** Call `w.Launched` before
  typing at a new fake agent (a line typed before the terminal is raw does not
  submit to Claude). Before delivering to a new agent, await its session's
  `idle` state, not text on its screen, or delivery can return
  `skipped_pending_approval`. A Claude's session shows idle before its mod
  first polls, and until that poll the daemon refuses the user's words and
  queues a ring. `Launched` returns a fake Claude only after that poll, so
  call it before delivering to a Claude too.
- **Running real Claude Code in a stack through `ATTN_CLAUDE_EXECUTABLE`
  alone.** Every world links the fake agent into its `bin/` as `claude`, ahead
  of your PATH. A version manager's wrapper, such as mise's, runs the first
  `claude` on PATH, so the session runs the fake and the mock model sees no
  request. Start the stack with `testworld.WithRealClaude(path)`, which leaves
  `claude` out of `bin/`.
- **`inWorld` starts a world with no agents.** Name the fake agents the world
  needs in `newWorld(t, agents...)`, or use `inWorldWithFakeTerminals` for fake
  terminals.
- **Reading keystrokes from a Claude on a fake terminal.** Such a Claude
  runs with a fake mod, as every world's Claude does, so attn's own delivery
  reaches it with no keystroke and adds nothing to `Pasted()` or `Inputs()`.
  Read what the agent took with `terminalClaude.prompts()`. The mod holds what
  arrives during a turn until `reply` reports the Stop, so end the turn before
  expecting the next prompt, and assert that attn gave the agent nothing with
  `givenContaining`, which also counts what the mod holds. The mod runs from
  the spawn: for the time before Claude Code has started, call
  `w.terms.StartNextClaudeLate()` before the spawn. To test typing itself,
  start `w.typedAgent`, a plugin agent attn types into.
- **Native wire tests (`attn-testkit`).** Omit empty optional fields in command
  assertions (`request.get("field").is_none()`). Assert
  `world.runtime_is_at_rest()` when proving an idle screen stops repainting.
  Measure per-frame work with `attn_testkit::allocations::made_here()`, never
  wall time.
- **Stepping a connected home/outpost pair in a stack.** Advance in steps
  shorter than `bridge.StallAfter` and `AwaitTimer(bridge.StallTimer)` after
  each, or use `s.FireTimers(bridge.RetryTimer)` when a redial retry may or may
  not be armed.
- **Stepping a clock past the Claude mod's reach window.** The mod's clock,
  real Claude's or the fake agent's, does not step, so an advance past the
  reach window (`claudemod.ReachTimer`) while the mod is between two polls
  reads to the daemon as a mod that fell silent, and the daemon forgets the
  mod. Advance once the mod holds a poll open:
  `s.AwaitArmed(claudemod.PollHoldTimer)` in a stack,
  `w.awaitArmed(claudemod.PollHoldTimer)` in a world.

### Time

- Connecting a peer after the step it then waits for. The daemon sends an
  event only to clients connected at that moment, so an update from a daemon's
  startup work is lost to a peer that connects after `w.restart()` or
  `s.Start()`, and the wait hangs. Connect first when the test starts the
  step. Otherwise accept what the peer learned on connecting:
  `testworld.AwaitSessionFromConnect` for a session, `p.Initial` before an
  `Await` for anything else. A refresh that finds no change publishes nothing,
  so it cannot stand in for the lost event.
- Waiting for one signal and then asserting a state that comes after it.
  The wait passes on a precursor and the read races: the first
  `settings_updated` with `theme=dark` before the frame carrying
  `default_terminal_model_claude`, `session_unregistered` before the arrangement
  without the pane, an earlier toast still showing, half a terminal row.
  Make the wait the assertion: await every value the test then reads, in
  `testworld.Await`'s predicate or the native driver's `state` `expect`.
- Moving a clock before an asynchronously armed timer exists. Wait for the
  timer by the name its package gives it before calling `w.advance(d)` or
  `s.Advance(d)`: `w.awaitTimer(name)` in a world,
  `s.AwaitTimer(name)` in a stack.
- Waiting a while to show that something never happens. Advance past the moment
  it would have happened: `w.advance` returns once the daemon has settled, and
  `synctest.Wait` once every goroutine in the bubble waits.
- Flagging `time.Now()` inside `synctest.Test` as a live-clock bug. `time.Now()`
  reads the bubble's clock, which moves only while every goroutine in the bubble
  waits. So a `time.Since(before) != 0` in a bubble means the call waited on a
  timer.

### Internals

- Writing store rows or reading daemon structs to set up or check state.
  To set a session's state, spawn a fake agent and have it `Reply` with the
  state marker. For state from before a restart, create the state through the
  protocol and call `w.restart()`. To check a result, request it over the
  protocol or through the CLI.
- Asserting on a log line, such as one saying mail was claimed. Await the
  event on a connected peer.
- Poking launch internals to catch an agent mid-boot. `w.HoldNextBoot()`
  holds the fake agent, not the daemon, and orders a daemon step only if that
  step waits for the agent every time. To fault a daemon step, hold it at its
  own pause point (`w.PauseAt`, `s.PauseAt`, `s.StartCrashingAt`; see
  `docs/internal/testing.md`), arm the fault, then release it.
- Awaiting a state that may already hold as proof that your action was
  processed. Await a receipt that only the awaited step can produce, such as
  a fresh label.

### Flaky tests

- A `synctest.Test` that hangs until the test alarm, with a goroutine in
  `sync.Mutex.Lock` in the dump. `synctest.Wait` does not count a mutex wait as
  durably blocked, so it never returns while the mutex's holder waits for the
  test. When the code holds a lock across a call the test answers, make that
  lock a channel of one. Never add a
  timeout to the test.

## Finish

Before landing or opening a pull request, run the `verify-tests` skill on the
change. When landing on `main`, `land-on-main` runs `verify-tests` as an
independent review.
