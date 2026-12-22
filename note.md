Fixes two P1 bugs from review pass 179 (unit C):

- **Reopen hidden Codex/OpenCode sessions (`89aff12`):** `reopenSessionRuntimeProtected` now enters via `beginAttachedRun` when `sessionPhase` is `sessionPhaseHidden`, unblocking `attn session reopen`, `attn seed resume`, and automation recovery for hidden local `InServer` terminal sessions.
- **Prevent pre-bind monitor bus-hold leaks (`bb57bb3`):** `Registry.Start` now runs the daemon's binding callback atomically under `m.mu` before exposing the monitor in `r.monitors`, and `publishOrQueue` reads `m.session` once so concurrent monitor saves cannot leak a global `eventBus.Hold` or drop `reactMonitorView`.
