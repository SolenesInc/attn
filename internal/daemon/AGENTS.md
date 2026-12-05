# Daemon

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
