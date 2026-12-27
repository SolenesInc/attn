The Go bridge that the tests use to judge the Rust daemon speaks TLS only, as the daemon does. Its SSH transport had no caller: nothing set `DialConfig.SSH`, and no test sent SSH to the Go server.

```mermaid
flowchart LR
  T[Go tests] --> B[internal/bridge] -->|TLS| D[Rust daemon]
  B -. "SSH, removed" .-> X[nobody]
```

With one transport left, the `transport` interface and the peek at the first byte go too. `TestDaemonBridgeTransportSelectionTable` still plays an old SSH outpost, which the home must refuse with "choose Update".

**Two repairs of the earlier deletions, found by the review of `main`.** The `realclaude` tests of `cmd/attnd` compile again, and the gate and CI now vet that tag (about 4 seconds). The Agent SDK sweep skips options that are only planned; with a made-up planned option it failed before and passes now.
