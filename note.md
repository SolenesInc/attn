A landing no longer starts the full list of Mac tests. Until today every push to `main` did, and each list needs 4 to 5.5 hours of Mac time. The next landing replaced the run that was still waiting, so almost none finished: of 316 runs from 24 to 26 December, 262 never ran and 1 was green. We get 5 Macs at once, so these runs also kept everything else waiting that needs a Mac.

The workflow now starts for a push only when that push changes `.github/release-candidate.yml`, the file that every release commit writes.

```mermaid
flowchart LR
  L[Landing on main] --> X[Linux checks only]
  R[Release commit] --> M[Full Mac list]
  N[Every night, 03:17 UTC] --> M
  D[Started by hand] --> M
  M --> T[A release waits for this list]
```

The price: a fault that only a Mac shows can stay on `main` until the night. Before landing, a change to Mac code still runs the tests of that part on a Mac, by name. A small Mac part that runs after a landing is being built.
