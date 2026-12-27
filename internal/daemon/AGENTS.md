# Daemon

The daemon is `rust/attnd`. The Go tests here judge it, over its sockets and
through the `attn` command.

## Protocol tests

A daemon or WebSocket test models what the app does, in the order the app does
it: spawn the session into its profile with a placement on a desktop, then close
it through the session close. When the app's flow changes, the tests change in
the same PR. A test that passes while a user can reproduce the error in the app
is a test bug. Assert the protocol state the app sees, and do not keep a daemon
compatibility path alive to spare an old test flow.

## Correction record

| Class | Instance | Prevention |
|---|---|---|
| Persistent SQLite write paired with a separate non-atomic publish of its fact | learning the projects directory (`efcdd666d`) | Test: `bus_atomic_stack_test.go` |
| Selective durable-consumer wake missing overtaken, re-enabled, or lagging-on-restart commits | `announce` and `init_consumer` of the bus, and enabling a consumer again (`8613bc838`) | Test: `garden_consumer_wire_test.go` |
| Sending a default name (the folder's, or the repository's before the folder is known) as a session's label, which the store filed as the user's own name, so auto-titles never run | the app's `spawn_then` sending the folder name (fixed in `d8a858138`); the spawn pipeline sending the repository name (fixed in `1cebf3348`) | Type: `add_checked` and `add_checked_unless_teardown` in `rust/attn-store/src/store_sessions.rs` take the user's chosen name as their own argument and store it only with a new row; a record's `label` never sets it, and only a rename changes it. A spawn's `label` is the caller's choice. Test: `routed_start_wire_test.go:TestAnAgentStartedByRepositoryIsTitledFromItsFirstPrompt` |
| Deciding a session directory is missing from an ad hoc filesystem check, or starting work in a caller's raw cwd, so a refusal runs before recovery can and a removed directory reaches the harness | delegation refusing on its own check, a failed spawn decorated with a stat, and a reopen deciding `dir_missing` from a stat | Type: `rust/attn-git/src/checkout.rs` decides from an inspection made on the directory's machine; reopens, resumes and delegated starts take its `Admission`, and a start on a machine takes a `Ready` |
| A fake agent answering a shape no real agent was measured sending, so wire tests pass while users see the bug | the stand-in claude's `initialize` account with an invented `tokenSource` `claude.ai` (`3c5d90025`, fixed in `8a38e6f49`); the fake Sigma server's 300 ms idle grace (fixed in `3e8e11969`) | Structure: the stand-in claude and `mockClaudeChat.mjs` answer only the accounts `sdk-parity account-answers` records in `internal/fakeagent/journals/claude.accounts.json`, and `TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered` fails until they come from the pinned CLI. Guidance: `verify-tests` asks for the recording or receipt behind each fake answer |
