# make copies programs that another machine built

`make` can now take `attnd`, `attn` and `attn-pty-host` from another machine that built the same source, instead of compiling them. Name that machine's build store, and `make` asks it over ssh before it compiles:

```
$ ATTN_BUILD_STORE=ai-sandbox:.cache/attn/rust-builds make install
rust-build-store: rust-attnd for x86_64-unknown-linux-gnu was built ahead, fetched from ai-sandbox in 9 s
```

Compiling that program took 18 minutes on the busy machine that built it. When the machine has no match, doesn't answer or stalls, `make` says so and compiles as before:

```
rust-build-store: ai-sandbox has no attn for x86_64-unknown-linux-gnu from this source, so it is compiled here
rust-build-store: ai-sandbox did not answer, so attn is compiled here
```

```mermaid
flowchart LR
  P[provide] --> L{in this machine's store?}
  L -- yes --> U[use it]
  L -- no --> Q{release build and ATTN_BUILD_STORE set?}
  Q -- yes --> F{fetch over ssh, at most 120 s}
  F -- arrived --> U
  F -- no match, no answer, too slow --> C[compile and store]
  Q -- no --> C
  C --> U
```

A machine that doesn't answer costs 3 seconds for each program. Debug builds never ask.

**Update attn** builds the Linux programs for outposts too. That build ran with only the daemon's environment, which lacks your shell's variables when the app started the daemon. It now gets your login shell's environment, as the build of the app already did.

`ATTN_BUILD_STORE_LIMIT_GB` limits a store as a whole, for a machine that builds ahead.
