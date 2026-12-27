After a landing, the app's acceptance run should start about 3.5 minutes sooner.

The job that builds the app also ran two groups of tests against it: `TestTheNativeApp…` and `TestModules…`. They took 211 seconds in run 52049864052. The acceptance run, which drives the app like a user, needs only the built app, but it waited for those tests too.

```mermaid
flowchart LR
  subgraph Before
    B1[Build the app] --> T1[Stack tests, 211 s] --> S1[Acceptance shards]
  end
  subgraph After
    B2[Build the app] --> S2[Acceptance shards]
    B2 --> T2[Native app stack]
  end
```

The tests are now a job of their own, `Native app stack`, on a second machine. They run as before, against the same built app, and a failure still fails App acceptance. Most of their time was Go compiling them from nothing, so the job also starts from the compiled Go code that the Daemon jobs keep.

The next full run on `main` shows the real times. They go on the seed `s-sbxwnz`.
