# A daemon change runs the tests of its own crates before landing, not of all 25

attn's daemon is a set of 25 Rust libraries and programs, called crates. Before a change lands on `main`, attn's gate checks it on Linux. Since 24 December the gate ran the tests of all 25 crates, also for a change in one of them. On 26 December that part took 714 seconds in one landing.

The gate now runs the tests that belong to the change. The compiler still checks everything first.

```mermaid
flowchart TD
  C["A change"] --> K["The compiler checks all 25 crates<br/>and all of their tests"]
  K --> Q{"Which tests run?"}
  Q --> A["Crates that the change touches"]
  Q --> B["Crates whose code names<br/>a changed file or its folder"]
  Q --> D["Single crate tests that failed on main<br/>and have not cleared"]
  Q --> E["All crates, when a shared dependency<br/>or build setting changes"]
  A & B & D & E --> M["main"]
  M --> L["GitHub runs every crate's tests on Linux"]
```

**Example.** A change to `internal/modules/guide.md` touches no Rust file, but the crate `attn-modules` builds the guide into the daemon and names that folder in its code. So the gate runs the tests of `attn-modules` and of no other crate.

I replayed the rule on 325 commits that touched the daemon since 25 December:

| Crates the gate would test | Commits |
| --- | --- |
| one | 204 |
| two | 66 |
| three to fourteen | 54 |
| none, because no crate reads the file | 1 |

7 of those commits also changed a shared build setting or dependency, so they run all 25.

**The price.** A change can break a test of another crate, and then GitHub finds it after the landing. In 273 gate runs since 24 December that would have happened at most three times.

**For whoever writes a crate that reads a file outside `rust/`:** write the file's path in the crate's code. The gate finds the crate by that path.
