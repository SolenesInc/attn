The fast-run wire test now waits for the idle turn opened after background work finishes before settling it.

At startup, the daemon emits more than one idle frame with an owed turn, and the test only consumes the first one. After the background-work step, the test called `App::await_session` to wait for the next owed idle turn. Because `await_session` scans untaken frames from the start of the connection, it matched a leftover startup frame immediately and sent `settle_turn` while the daemon was still opening and saving the new turn, causing intermittent `settle was not saved because the turn changed` refusals.

Switching that wait to `App::await_state_after(&parked, ...)` requires a frame whose `state_since` is strictly later than the background-work state, so `settle_turn` only runs once the new turn is open.
