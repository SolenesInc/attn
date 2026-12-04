Removes the remaining dedicated-PTY-worker code, the legacy per-session `watch` fallback, and the leftover `harness.DirectLaunchOpts` translation layer after `fe9dfb172` and `cba1cc461`.

- `watch_all` handshake timeouts on the shared PTY host now retry via `serveSharedHostMonitor`'s existing reconnect/liveness loop instead of degrading to per-session streams or setting `legacyLifecycle = true`.
- Deleted Go PTY handoff/adoption machinery (`internal/pty/handoff.go`, quiescing, input-pause handoff, `ghosttyvt.HandoffVT`/`TotalRows`/`TrackPoint`, and block restoration), collapsed `WorkerBackend`'s persistent RPC helpers into `callResultSharedPersistent`, and dropped `ModeProvider.PTYBackendMode()`.
- Replaced `harness.DirectLaunchOpts` and throwaway `*exec.Cmd` allocations in `claude` and `codex` with `LaunchRequest.Normalize(facts)` and direct `[]string` argv/env construction.
