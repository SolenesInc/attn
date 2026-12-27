# wsctl is a Blood program now

`wsctl`, the small client agents use to drive attn's daemon by hand, is now written in Blood instead of Go. It is the first of attn's own tools to move. You run it the same way: in a drive-attn shell it is still `wsctl list`, and elsewhere it is

```sh
./scripts/blood run wsctl.main -- list
```

`scripts/blood` finds the compiler, gets the version that `workspace.blood` names if the machine has another one, and fetches the packages the tools use. Building attn itself does not need Blood.

```mermaid
flowchart LR
  callers["drive-attn shell, rehearsal,<br/>workflow-eval, agent-bench"] --> wrapper["scripts/blood"]
  pin["workspace.blood<br/>version 0.0.25"] --> wrapper
  wrapper --> tool["blood/wsctl"]
  tool -->|WebSocket| daemon["attn's daemon"]
```

The new program was compared with the old one on 60 recorded conversations, on Linux and on a Mac, and against a real daemon. It behaves the same, except for two faults that are now fixed:

- A misspelled instance name used to connect to your production daemon without a word. Now it is refused:

  ```text
  $ ATTN_INSTANCE='my inst' ./scripts/blood run wsctl.main -- list
  error: invalid ATTN_INSTANCE="my inst": must match ^[a-z0-9][a-z0-9-]{0,15}$
  ```

- `chat-rows` printed a memory address where the number of the first row belongs.

The first run on a machine takes about 25 seconds, because it fetches packages and compiles. After that a start takes about a tenth of a second.
