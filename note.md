Rust now rejects a call that queues a command and ignores the runner it gets back. The first command for a key needs someone to run it. Dropping that runner drops the commands still waiting under the key.

The runner already carried a warning. A caller sees an `Option<Runner>`, though, and the warning didn't reach through the option. The queue operation itself now tells the caller what to do. Here is what a temporary caller saw in the Rust workspace.

```text
$ cargo check --locked --offline -p attn-rt --test obligations_probe
error: unused return value of `KeyedOrder::<K>::queue` that must be used
   |
13 |     order.queue(key, Box::pin(async {}));
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = note: if a runner comes back, await runner.run() or the queued commands are dropped
```

The same check covers queue delivery outcomes and guards for locks, timers, event delivery, lifetime tracking and process starts. Rust also rejects a lint expectation once the reason for it disappears. An explicit discard such as `let _ = …` still calls for judgment in review.
