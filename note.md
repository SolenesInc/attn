Live sessions waiting for approval or user input keep their state across a daemon restart, and unread mail waiting for them rings through Claude's mod as soon as the daemon comes back.

When the daemon restarts and reconnects to running terminals, each terminal host replays the last program status it saw, which is often an older `working` signal recorded before an approval or question hook arrived. Because monitor recomputation now runs synchronously when evidence arrives, that replayed signal resolved immediately before terminal recovery read the session's saved state and seeded its recovered approval or question evidence. Overwriting the session to `working` in the store erased the pending approval permanently and caused startup inbox recovery to defer unread mail instead of ringing the session.

The monitor registry now holds recomputation when monitors start (`StartSessionMonitors`), recording incoming evidence and flagging monitors that need a pass while still publishing explicit state changes. Once terminal recovery and stale-terminal upgrades finish (`ResolveDueMonitors`), the registry releases the hold and resolves every pending monitor against the complete evidence before inbox recovery and client initial state run.

```mermaid
sequenceDiagram
    participant PTY as Shared PTY host
    participant Daemon as Startup recovery
    participant Monitor as Session monitor

    Daemon->>Monitor: StartSessionMonitors (hold recompute)
    Daemon->>PTY: recover_pty_backend
    PTY-->>Monitor: replayed program_status=working (T1)
    Note over Monitor: Evidence stored, recompute deferred
    Daemon->>Monitor: recover_live (seed approval/question at T2 > T1)
    Daemon->>Monitor: ResolveDueMonitors (release hold, recompute)
    Note over Monitor: T2 > T1 keeps pending_approval / waiting_input
    Daemon->>Daemon: RecoverInboxAfterRestart & FinishRecovery
```
