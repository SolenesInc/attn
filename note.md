`session.state.changed` now says who settled a turn: `settled_by` is `user` (app or phone settle, auto-settle, snooze, an ask answer), `agent` (the agent's own `attn turn settle`) or `attn` (a quiet notification run taking the turn back). The analytics `bus` stream keeps it in plain text, so the attention supervisor's reports can tie each settle to its session. Other state facts still carry no payload.

The turn stamps can't tell these settles apart, so the monitor records who settled beside `SettledAt`. This is not persisted, because it is read only when `SettledAt` advances.
