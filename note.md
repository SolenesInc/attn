Delete the fake Codex's plain TUI, which nothing launches since every Codex session runs on the shared app server (e95fb84d7). Child 3 of plot s-292b5k (seed s-kfke2h).

- Proof: go build, go vet and staticcheck of internal/fakeagent pass. The Codex and Remote tests in internal/daemon (82s) and cmd/attnd (107s) pass. native-codex-shared passed on CI's Linux: https://github.com/SolenesInc/attn/actions/runs/47837829081
- verify-tests (Sonnet): no P0 or P1. With the fake's refusal path logging its argv, the daemon, attnd, harness, testworld and fakeagent packages never reached it.
- mockAgent.mjs keeps its TUI: Claude and Codex launches share it, so it is not a Codex-only branch.
