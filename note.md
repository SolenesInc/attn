A landing now starts its builds and tests sooner. The gate, the checks that `land` runs before it pushes, used to run the script tests and the phone app's checks one after the other and only then start to compile. Both now run beside the builds and the landing tests.

```mermaid
flowchart LR
  subgraph Before
    A[short checks] --> B[phone checks] --> C[script tests] --> D[clippy, builds and landing tests]
  end
  subgraph After
    E[short checks] --> F[clippy, builds and landing tests]
    E --> G[phone checks]
    E --> H[script tests]
  end
```

In 20 gates on ai-sandbox on 27 December 2026 the landing tests started 54 seconds after the gate in the median, and 278 seconds after it in the worst case. Most of that wait was these two steps. How much shorter a whole gate gets is not measured yet: more now runs at once, so each step can take longer.

A failure of either still stops the landing and prints its log, but you now see it when the gate ends instead of before the builds. That is rare: in the step records of ai-sandbox the script tests failed in 1 of 82 runs and the phone checks in 0 of 13.

Choosing which script tests to run still comes first, because its answer decides whether they run at all.
