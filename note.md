# Routed starts: the balancer, pins and default clones

Daemon half of the routed launcher, behind `repository_resolver_enabled` (off by default). The app half is `routed-launcher` (s-a8fttf).

```mermaid
flowchart LR
  S["spawn_session {repository}"] --> P{pinned?}
  P -- yes --> M[pin's machine]
  P -- no --> R["read + scan every machine at once, ≤ 1 s"]
  R --> K["fewest agents/core, not strained → clone holder → home → free memory"]
  K --> M
  M --> St[session stored on that machine] --> L["launch step: find (default clone first) or clone"] --> T[terminal starts in the clone]
```

- A start names a repository instead of a folder. It is stored on its machine before launching, so a start still launching counts as an agent there.
- New protocol: `spawn_session.repository`, `repositories_read` → `Repository{identity, name, last_used, pinned_to, places[]}`, `repository_pin`, `repository_default_clone` → `repository_choice_result`, `RepositoryPlacement.pinned_to`, `MachineVitals.at_once`.
- New table `repository_choices` (one pin per repository, a default clone per repository and machine), moved by machine adoption and dropped when an outpost is forgotten.
- `attn delegate --repo` without `--host` follows a pin.

Trade-off: when a machine stalls, every routed start waits the full 1 s deadline before picking among the rest. Measured on oma with ai-sandbox and attn-linux as outposts: 32–82 ms with every machine answering, 1.01–1.04 s with one stalled. Two starts sent in the same instant can pick the same machine, because neither is stored until its pick ends.
