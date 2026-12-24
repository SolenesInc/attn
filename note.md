The Rust `attnd` now keeps its data through the `attn-store` crate, the conversion of Go's `internal/store`. It had its own partial copy of the sessions, profiles, desktops and launches, which this removes. No app, package or release contains this daemon.

```mermaid
flowchart LR
  subgraph Before
    D1[attnd] --> C1[its own store: part of sessions, profiles, desktops]
    C1 --> F1[(home.db)]
  end
  subgraph After
    D2[attnd] --> S2[attn-store: the methods of Go's store]
    S2 --> F2[(home.db, mirror.db, machine.db)]
  end
```

What the Rust daemon does otherwise now, as Go does:

- The facts of a close go out after the close is committed.
- Closing a session also closes its asks and its bots.
- A launch keeps its request, its launch intent and its folder as a recent location. So Go's daemon can bring a shell back after a reboot, and can finish a launch that a kill cut, when the Rust daemon started it.
- A launch that is dropped goes through Go's `Remove`.
- After a restart, a launch that Go left half done is marked failed at the step where it stopped. The finished steps before it stay done.
- Numbered desktops are created when a client asks for them.
- Sessions of other machines are listed, and recovery leaves them alone.
- A session's state time moves only when its state changes.
- Who holds a terminal is shown only to that terminal's profile.

Two parts stay in the daemon until their own packages are converted: the notification of the event log's pin alarm, and what is saved of a session's runtime.

An independent reader compared the change with Go. The launch step and the profile of a stored launch come from that reading. One difference stays: a close looks only for a stored launch, where Go also asks for the lifecycle phase. Go sets that phase from the same stored launch.

A session's state and its reason now come from the converted session monitor, which landed while this change waited, and they are saved through the crate.

No Mac has run this exact commit yet: GitHub had none free for 35 minutes. An earlier Mac run, before the rebase onto the session monitor, passed the daemon's Go tests except one on a background job, which fails with Go's backend too and is corrected on `main` (`93441c41e4`). It stopped there, before the comparison of the two daemons. A Mac run of the landed commit follows.
