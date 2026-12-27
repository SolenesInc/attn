App acceptance in CI should end about six minutes sooner. The app and the daemon now compile at the same time instead of one after the other.

```mermaid
flowchart LR
  subgraph before
    d1[Daemon build 424 s] --> a1[App build 567 s] --> s1[Shards 140 s]
  end
  subgraph now
    d2[Daemon build] --> s2[Shards]
    a2[App build] --> s2
  end
```

The app build used to wait because the packed app contains a copy of `attnd`. Now the app is packed without it, and each shard adds the `attnd` that the same run built. On oma that step took 3 seconds.

The app also contains its instance's port. Only `attnd` can reserve a port, so the new build uses the one the CLI works out, which is the same on a machine with no other instance. If the two ever differ, the step stops with an error instead of testing an app that calls the wrong port.

I built the tree without `attnd` on oma, packed it, unpacked it, added `attnd` and started that binary. Pull requests, macOS and an app matrix started by hand build as before. The full effect shows in the next run on `main`.

The second change is for the native app's own tests. They took 808 seconds in one job on the slowest runner type. `attn-app` now gets a machine for itself, and a second machine tests the other crates and repeats the wire tests as Linux. The same tests run.
