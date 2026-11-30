A chat still shown in the app now catches up when its outpost comes back. When the bridge to an outpost drops, `courier_ended` names that outpost. The app keeps the chat's rows, shown as not live (`Live::Away`), and watches again with its courier id and the last number it applied on the first `outposts_updated` that shows the outpost reachable. It gets only the gap while the owner keeps the courier. A closed chat, and a courier the owner ended (such as for a closed session), do not watch again.

```mermaid
sequenceDiagram
  participant A as App
  participant H as Home
  participant O as Outpost
  H--xO: bridge drops
  H-->>A: courier_ended {outpost}
  Note over A: Live::Away, kept rows shown as not live
  H-->>A: outposts_updated (outpost reachable)
  A->>H: chat_watch {courier, resume: n}
  H->>O: courier channel {resume: n}
  O-->>A: courier {n+1}: the gap
```
