attn-pty-host gains a harness host mode (`--harness-host`): one process per machine that will run each chat's ACP harness command on pipes, journal every line both ways, pass each numbered line once, stop a command with everything it started, and outlive the daemon. `internal/acp` reads those journals into the chat log so a daemon killed at any point applies every line once and sends every line once. Nothing starts a harness host yet; the ACP adapter (plot s-02kyhc, child s-9wszt7) wires it in behind `chat_agents_enabled`.

```mermaid
flowchart LR
  conn[acp.Conn in the daemon] -- write seq,line --> host[harness host]
  host -- stdin --> agent[harness command]
  agent -- stdout --> host
  host -- appends --> journal[(journal)]
  host -- watch: grew --> conn
  conn -- reads offset.. --> journal
  conn -- one commit: entries + offset + outbox + waits --> chatlog[(chatlog.db)]
```

Idle cost (measured, Linux): 1.8 MiB PSS with no commands, about 85 KiB and two threads per command, no CPU or wakeups while quiet.
