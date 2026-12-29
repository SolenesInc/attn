# A search for workers leaves out their steps

A search by `worker_of` gave every seed that a bot's agents work on. A worker that split its seed into steps
therefore counted once for each step.

- **Now:** a seed is left out when any seed above it has the same agent. The rule is that of `top_of` in the
  Workers tab, and holds for a bot's id and for a session's id.
- **What changes for a reader:** a word that stands only in a step finds nothing, because a hit is a worker.
- **Who asks this way:** the Workers tab and the phone. Both use `garden_search`.

## Proof

`bot_worker_search` (new, in the Rust test world) starts a worker, its helper and their steps. It fails without
the rule (5 seeds instead of 2), and with a rule that looks only at the next seed above (3 instead of 2).

One reviewer read the change and found no P0 or P1. Its smaller points are in: the test's third kind of step, the
two schema comments and this message's wording.

Seed: s-38ymnz
