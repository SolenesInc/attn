A test about watched folders no longer fails when the machine is busy.

It guards this promise: while a folder is one profile's Notebook, an app in another profile that watches the folder hears nothing of what changes in it.

The test wrote `one.txt`, waited until the owner heard of it, handed the folder back, and then checked that the other profile had heard nothing. But the daemon can report one written file twice, since the system tells of its creation and of its content separately. On a busy machine the second report went out after the folder was handed back. By then the other profile may hear it, and the test called it a leak.

```mermaid
sequenceDiagram
  participant T as Test
  participant D as Daemon
  participant B as Other profile
  T->>D: writes one.txt
  D-->>T: owner hears one.txt
  T->>D: owner lets the folder go
  D-->>B: one.txt again, now allowed
  Note over T: counted as a leak
```

The test now waits for a second file's report and checks what the other profile heard before the owner lets the folder go. It fails 3 of 3 times when the daemon's own check is taken out, so it still finds a real leak. Under load, 43 of 360 runs failed before and 0 of 360 fail now.
