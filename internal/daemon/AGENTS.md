# Daemon

The running daemon is `rust/attnd`. The code here is the Go it was converted
from, and the tests here judge the Rust daemon.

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
| Publishing one bus fact per loop iteration instead of batching | `session_cost.go:publishSessionCostReprices` | Check: `scripts/buslint` (`make lint-go`) |
| Persistent SQLite write paired with a separate non-atomic `publishFact` | `ws_settings.go:learnProjectsDirectorySet` (`efcdd666d`) | Check: `scripts/buslint` (`make lint-go`) and test: `bus_atomic_stack_test.go` |
| Selective durable-consumer wake missing overtaken, re-enabled, or lagging-on-restart commits | `internal/bus/bus.go:Announce`, `internal/bus/bus.go:initConsumer`, and `ws_bus.go:handleBusSetConsumerEnabled` (`8613bc838`) | Test: `garden_consumer_wire_test.go` |
| Sending a default name (the folder's, or the repository's before the folder is known) as a session's label, which the store filed as the user's own name, so auto-titles never run | the app's `spawn_then` sending the folder name (fixed in `d8a858138`); `spawn_pipeline.go:normalizeSpawnRequest` sending the repository name (fixed in `1cebf3348`) | Type: `store.Add`, `AddChecked` and `AddCheckedUnlessTeardown` take the user's chosen name as their own argument and store it only with a new row; a record's `Label` never sets it, and only a rename changes it. A spawn's `label` is the caller's choice. Test: `routed_start_wire_test.go:TestAnAgentStartedByRepositoryIsTitledFromItsFirstPrompt` |
| Deciding a session directory is missing from an ad hoc filesystem check, or starting work in a caller's raw cwd, so a refusal runs before recovery can and a removed directory reaches the harness | `delegationCheckout` refusing reopen and delegation, `startOnMachine` decorating a failed spawn with `os.Stat`, `sessionConversationSurvives` setting `DirMissing` from `os.Stat` | Type: only `internal/daemon/internal/checkout` and the `checkout_inspect` producer in `checkout_machine.go` read `CheckoutInspection.Exists` and `IsDirectory`; `sessionReopenPlan`, `buildStoredIntentSpawn` and delegated spawns take an `Admission`, and `prepareMachineAgent` takes a `Ready`. Check: `scripts/remotepathlint` (`make lint-go`) also refuses a `SpawnOptions.CWD` not taken from a `Ready`, and allows the unchecked `checkout.AdmitRecorded` and `checkout.ChatDirectory` only in the starts that checked nothing before; fixtures in `scripts/remotepathlint/main_test.go` |
| A fake agent answering a shape no real agent was measured sending, so wire tests pass while users see the bug | the stand-in claude's `initialize` account with an invented `tokenSource` `claude.ai` (`3c5d90025`, fixed in `8a38e6f49`); the fake Sigma server's 300 ms idle grace (fixed in `3e8e11969`) | Structure: the stand-in claude and `mockClaudeChat.mjs` answer only the accounts `sdk-parity account-answers` records in `internal/fakeagent/journals/claude.accounts.json`, and `TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered` fails until they come from the pinned CLI. Guidance: `verify-tests` asks for the recording or receipt behind each fake answer |
