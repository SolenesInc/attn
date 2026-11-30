A Sigma session is now a chat: attn starts its conversation on the Sigma server with `conversation/start` and runs no terminal or `sigma` command line, which Sigma's main no longer has (Sigma 33d77b6 deleted its TUI). The session shows in a new `chat` desktop pane with no terminal. The app draws a "Chat" placeholder there until the chat tile (s-cn2767) draws its timeline from the courier. Until the composer lands, the conversation takes the launch's prompt, annotations and agent messages.

Close interrupts the run, and reopen, resume and reload start the same conversation by id. Workers, crew members, delegations and outposts get chats too, and a chat counts as live while it is open. A migration turns every older Sigma session into a chat on the conversation it ran. It converts nothing on today's production data.

```mermaid
flowchart LR
  L[launch] --> R{Facts.Chat?}
  R -- no --> T[terminal_start: PTY]
  R -- yes --> C[chat_start: conversation/start + submit]
  T & C --> M[startOnMachine: copy rows, monitor, routing to the owner]
```
