brout's API (`POST /v1/systemone`, `GET /v1/models` at `brout.listen`, `127.0.0.1:7979` by default) now answers on every attn machine, not only the home. An outpost sends each connection to the home on a new `brout` bridge channel and the home serves it with its own handler, so the TypeSafe key never leaves the home; while the home is unreachable the outpost answers `503` with brout's `unavailable` error naming the home. `brout.state` on an outpost reads `serving <address>, forwarding to <home>`. After a home move, the old home forwards to the new one.

```mermaid
sequenceDiagram
  participant Q as program on an outpost
  participant O as outpost daemon
  participant H as home daemon
  participant T as TypeSafe
  Q->>O: TCP to brout.listen
  O->>H: the connection, as a stream on the "brout" bridge channel
  H->>T: router.Decide with the home's key
  T-->>H: answer
  H-->>Q: brout's response, through the stream
```
