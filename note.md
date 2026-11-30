A Sigma chat on an outpost now reaches the home's apps. `chat_watch` routes by the session's placement: for an outpost session the home opens a courier channel on the bridge (either dial direction) and passes messages, acknowledgements and closes through, keeping only the route. An app that a dialing machine relays to its home takes the same path unchanged. `chat_rows` already routed by placement.

```mermaid
sequenceDiagram
  participant App
  participant Home
  participant Outpost as Outpost (owner)
  App->>Home: chat_watch {courier, resume}
  Home->>Outpost: open "courier" channel (off the app's pump)
  Outpost-->>Home: frame: kind, n, load bytes (credit-paced)
  Home-->>App: courier {n, load}
  Home-->>Outpost: credit return
  App->>Home: courier_ack {applied}
  Home->>Outpost: applied → courier.Ack
```

Placement: the channel is a non-bulk flow under the bridge's shared credit, fair-queued with terminals by bytes served and ahead of bulk, with at most the courier's 16 KB send-ahead plus one load in flight. Measured on a 2.8 MB/s memnet link: at 1 ms one-way, a saturating courier adds about 5 ms to a terminal's echo, against about 30 ms for a bulk flow. A cut bridge ends the watch with `courier_ended`. The owner keeps the courier for its grace time, so a resume after the bridge returns gets only the gap.
