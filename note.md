Outpost agents waiting for your input or ready to be closed no longer get permanently stranded after a daemon restart or disconnect, and delegates that open an ask for you now open their own turn immediately instead of notifying their dispatcher first.

### Waiting for outposts to finish recovering

Before this change, the home daemon ran its startup attention check as soon as it booted, before outposts had finished reconnecting and rebuilding their session monitors. When the home tried to inspect an outpost session, open its turn, or close a finished delegate while the outpost was still offline or mid-recovery, the request failed. Because the supervisor recorded the verdict before acting, it treated that stop as already judged and never retried once the outpost came back.

The supervisor now treats an outpost as ready only after its bridge session has completed recovery, and defers verdicts and escalations that hit an unavailable outpost instead of recording them as done. The diagram below compares what happens when the home restarts while an outpost is still coming back:

```mermaid
sequenceDiagram
    participant Home as Home supervisor
    participant Outpost as Outpost daemon

    Note over Home,Outpost: Before: verdict dropped permanently
    Home->>Home: Start up & run daemon_start check
    Home->>Outpost: Surface turn / close delegate
    Outpost--xHome: Outpost offline or still recovering
    Home->>Home: Mark stop as judged (never retried)
    Outpost->>Home: Reconnect & finish recovery
    Note over Home: Nothing runs; session stays closed

    Note over Home,Outpost: After: deferred until outpost recovers
    Home->>Home: Start up & check local sessions only
    Home->>Home: Defer any outpost timer that fires offline
    Outpost->>Home: Reconnect & finish monitor recovery
    Home->>Home: Run first daemon_start check & replay deferred items
    Home->>Outpost: Surface turn / close delegate
    Outpost-->>Home: Turn opened / session closed
    Home->>Home: Record verdict and surface
```

On later disconnects and reconnects of the same outpost, the home does not re-run a full startup scan over every session — it only replays checks, wait escalations, and dispatcher-silence notices that were deferred while the outpost was unreachable, so turns you already settled stay settled.

### Opening a delegate's turn when it asks you

When a delegated agent opened an ask for you (or the supervisor judged that it was asking you directly) and stopped quietly, the supervisor routed the alert to its live dispatcher first, asking the dispatcher to check on the delegate and open an ask. Only if the dispatcher stayed silent for five minutes did the delegate's turn finally open.

Now, any `asks you` verdict skips dispatcher notification and opens the delegate's turn directly, because only you can answer it. Unread reports and other non-ask delegate stops still notify a live dispatcher first as before.
