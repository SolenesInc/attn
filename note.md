A `drive-attn` check now releases its emulator, display and test instance when the check ends, even if its owner is killed. Previously an agent had to run another command to clean up. One phone check timed out and left its emulator rendering for six hours.

Give one foreground command the whole recipe. This Linux example starts a private display and a read-only copy of an Android virtual device. A second shell can source `/tmp/drive-attn-mycheck.env` while the recipe runs.

```bash
.agents/skills/drive-attn/scripts/run.sh mycheck --display --emulator myavd '
  ./attn daemon ensure
  adb get-state
  wsctl list
'
```

The caller no longer has to survive long enough to clean up. A supervisor outside the recipe stops its helpers before removing the instance. It claims only a fresh name.

```mermaid
flowchart LR
  subgraph Before
    A[Agent] --> E[Detached helpers]
    A -. later, if still running .-> C[Manual cleanup]
  end
  subgraph Now
    R[Foreground run] --> S[Supervisor]
    S --> W[Recipe and helpers]
    S -->|Recipe ends or owner dies| T[Stop helpers, then clean the instance]
  end
```

On Linux, a systemd user service stops even children that started a new session. On macOS, a separate watcher sees the owner's pipe close and stops the recipe's process group. You can exercise both paths with `scripts/drive-attn_test.sh`.

Each managed emulator has its own adb server. With two copies of the same Android device running, I killed the owner of `emulator-5556`. Its display, daemon and emulator all disappeared. An open shell on `emulator-5554` answered again over the same connection. To borrow a running phone instead, pass `ANDROID_SERIAL` without `--emulator`. Stopping the run leaves that phone alone.
