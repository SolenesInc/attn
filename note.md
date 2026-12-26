The app's builds now stay in the checkout, in `native/target`, like the daemon's builds in `rust/target`. Before, `cargo` put them in a folder of their own per machine, `~/.cargo/attn-native-build`.

**Why.** That folder existed so that a cleanup script could hold it within a size limit. The script went on 21 November, and nothing has limited the folder since: it held 181 GB on one machine and 64 GB on another. Since 26 December, `cargo` on the development machines runs through mbx, a build cache that keeps all build folders within one disk budget. mbx leaves a build folder alone when a project tells Cargo to put it somewhere else, as this setting did.

```mermaid
flowchart LR
  subgraph Before
    A[native/ in a checkout] --> B["~/.cargo/attn-native-build/…"]
    B -.-> C[no size limit]
  end
  subgraph After
    D[native/ in a checkout] --> E[native/target]
    E -->|with mbx: a link| F[mbx's folder, one disk budget]
    E -->|without mbx| G[in the checkout, goes with it]
  end
```

**What you notice.** The first build of the app after you take this commit starts from nothing. After that, builds work as before. With mbx, a second checkout takes most compiled crates from the first.

**What stays.** Checkouts from before this commit still build in the old folder, so the daemon keeps removing old build folders whose checkout is gone.
