Fixes P1 bug `0f27b19` (introduced in `e13ae98bd8`): an idle revived outpost session could become permanently wedged as `SessionPhase::Live` after a second outpost restart while the home stayed up.

### Why it happened and what changed

`recover_session_state` (`rust/attnd/machines/src/outpost_views.rs`) previously emitted every home recovery view with the constant epoch `home:<daemon_instance_id>` and `revision = prev_revision + 1`. Because `start_session_terminal` records the pre-revival `ViewMark` in `TerminalRegistry::started_from` and a fresh outpost monitor resets `revision` to `0`, an idle revived session that reached the same revision `N` before a second outpost restart recovered to the exact same `ViewMark`. `Daemon::liveness` then matched `started_since` and kept reporting the dead session as `Live`, blocking both automatic revival and `attach_policy = "revive"` until the home restarted.

Each call to `recover_session_state` now assigns a strictly monotonic epoch `home:<daemon_instance_id>:<recovery>` with `revision = 1`, so no recovery view can repeat an earlier `ViewMark` within a home's lifetime.

The sequence below shows how two outpost restarts of an idle revived session collided before and stay distinct after:

```mermaid
sequenceDiagram
    participant H as Home daemon
    participant O as Outpost daemon
    Note over H,O: Before fix (constant epoch home:D)
    O->>H: monitor E1 reaches rev N
    Note over O: Outpost restarts (PTY host lost)
    H->>H: recover_session_state -> (home:D, N+1)
    H->>O: revive -> started_from = (home:D, N+1)
    O->>H: fresh monitor E2 reaches rev N
    Note over O: Outpost restarts again
    H->>H: recover_session_state -> (home:D, N+1) == started_from -> Live (stuck!)

    Note over H,O: After fix (monotonic epoch home:D:<k>, rev 1)
    H->>H: recovery #1 -> (home:D:1, 1); revive -> started_from = (home:D:1, 1)
    O->>H: fresh monitor E2 reaches rev N
    Note over O: Outpost restarts again
    H->>H: recovery #2 -> (home:D:2, 1) != started_from -> Recoverable -> revives
```

### Verification

- `scripts/testworld.sh idle_revived_outpost_session_revives_across_repeated_outpost_restarts` — passed (`2.05s`); confirmed the test fails on unpatched `origin/main` with `session not found` on the colliding restart.
- `scripts/testworld.sh remote_terminal_attach_revives_and_shows_exit_screen_with_rewritten_session_not_found_text` — passed (`2.11s`).
- `./scripts/test-go.sh --packages -v -race -count=1 -run '^TestTerminalRunWaitsForTheFirstPromptAfterReload$' ./cmd/attnd` — passed (`7.64s`, both `local` and `outpost`).
- Pre-landing reviews: `verify-tests` caught a stale pre-prompt `STATE_IDLE` wait in the initial draft of the test (fixed by chaining `await_state_after`); adversarial `Surfaces & Machinery` reader caught redundant `Terminals::note_view` / post-call `latest_view_mark` invalidation machinery once recovery epochs are monotonic (removed); adversarial `Correctness` reader reported no findings.
