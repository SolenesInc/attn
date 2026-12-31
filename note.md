Stopping or replacing a transcript watcher no longer risks stranding a poll timer task forever or hanging a stepped clock.

When a transcript watcher schedules its next poll, the timer callback sends a completion channel to the watcher and waits for that pass to finish before returning. Inside Tokio's bounded `mpsc` channel, `send` reserves a slot and then pushes the value. If the watcher stops and drops its receiver between those two steps, the receiver has already drained the channel and the pushed value stays in the channel until the last sender is dropped.

Because the timer callback kept its own sender (`due`) alive across `passed.await`, it held the only remaining reference to the channel containing the very completion handle (`done`) whose drop would wake it. Dropping `due` immediately after `send` returns releases the channel so a stopped watcher always drops `done` and lets the callback exit.

How the race deadlocked before, and how dropping the sender after pushing resolves it:

```mermaid
sequenceDiagram
    participant Timer as Poll timer callback
    participant Chan as Bounded mpsc channel
    participant Watcher as Transcript watcher

    Timer->>Chan: reserve slot
    Watcher->>Chan: drop receiver (drains empty queue)
    Timer->>Chan: push done handle (returns Ok)
    Note over Timer,Chan: Before: Timer keeps due while awaiting passed -> done never dropped -> deadlock
    Timer->>Chan: drop(due) (last sender gone)
    Chan-->>Timer: channel drops done -> passed wakes immediately
```
