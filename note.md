With the experimental setting `launch_tile_enabled` on (off by default), the daemon places a new session's tile the moment it starts and runs its start as steps recorded on the session (`Session.launch`): reach the outpost, check the harness, sync the Notebook, start the terminal. A user-started launch that fails keeps its tile with the failed step and owes a turn until `retry_launch` or a close; an attn-started one is discarded as before, and a restart resumes an unfinished launch. The app does not draw the launch yet; with the setting off, placement and failures behave as before. `DesktopPane.status` and `error`, which nothing read, are gone from the wire.

```mermaid
stateDiagram-v2
  [*] --> placed: spawn_session
  placed --> steps: machine, harness, notebook
  steps --> running: terminal starts, launch removed
  steps --> failed: a step fails (user-started)
  failed --> steps: retry_launch
  failed --> [*]: close (no ledger row)
  steps --> [*]: attn-started failure or close
```
