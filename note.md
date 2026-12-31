Chat deadlines now survive machine sleep accurately, and tests that wait for the daemon to settle no longer outrun a chat finishing its post-drain log read.

Previously, two narrow timing gaps affected chat lifecycle tracking under stepped clocks:

1. Deadline start times (`idle_since`, `asked_at`, and `ending.at`) were recorded from the monotonic-stepped clock (`now`) while deadline checks compared against the wall clock (`wall`). After a machine sleep moved `wall` ahead of `now`, newly recorded timestamps looked overdue by the sleep duration. Recording those start times from `wall` keeps both sides on the same clock; in production `now` and `wall` are identical.
2. When a chat's watcher loop finished draining its agent's journal, the drain's clock hold dropped before the watcher read the chat log head again and parked. A test calling `settle` could advance the clock while that read was still in flight, renewing the session's last-used timestamp past the close deadline. Carrying a clock hold from `Chat::follow` through the watcher loop and dropping it only once every wake arm in `Chat::wait` is pending (and before pausing, stopping a given-up agent, or running `agent_ended`) keeps `settle` waiting until the watcher is truly at rest.

Below: how the watcher hold closes the post-drain gap before a test steps the clock.

```mermaid
sequenceDiagram
    participant Agent as Live agent
    participant Watch as Chat watcher
    participant Log as Chat log
    participant Clock as Stepped test clock

    Agent->>Watch: journal wakes watcher
    Watch->>Clock: take hold
    Watch->>Log: drain journal and commit idle
    Watch->>Log: read log head
    Watch->>Watch: check wake arms (all pending)
    Watch->>Clock: release hold on rest
    Clock-->>Watch: settle returns idle
```

In production, the real clock has no holds (`Hold(None)`), so idle chats wake nothing and add no allocations or timers.
