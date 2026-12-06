A routed start (repository, no machine; behind `repository_resolver_enabled`) now goes only to a machine that offers the chosen harness, and the launcher no longer refuses it because this Mac lacks that harness.

```mermaid
flowchart LR
  A[app: Enter on a repository row] -->|no host, no harness refusal| H[home: routeRepository]
  H -->|pin wins| M[pinned machine]
  H -->|asks every reachable machine: vitals, clones, agent catalog| P[pickMachine]
  P -->|drops strained, silent, and machines without the harness| M2[least busy of the rest]
```

- Fixes 371de98: the pick ignored the harness, so the least busy machine could lack it and the start failed at its harness step. A terminal starts anywhere; a machine that does not answer in time is left out like for vitals; the refusal names each machine and why.
- Fixes 7a9aa69: the app checked this Mac's harnesses before sending a start that names no machine, so a harness only an outpost has could not be started, and its harness control said so. A start that names the home or an outpost is still checked and marked.
- Not fixed here: 65b7715 (a fork clone is not reused by the PR picker) needs a decision on how a clone's identity is read, sent to the Orchestrator.
