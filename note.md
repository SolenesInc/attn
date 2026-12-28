Nothing changes for you yet. attn can now keep each chat in a file of its own as well as in the one database that has all chats. This is off unless the daemon starts with `ATTN_CHATS_IN_SESSIONS=1`, and it is the first step in moving chats to that storage.

The new file is a session of the kernel of attnx, attnx's library for storing what an agent did in small, all-or-nothing steps. The old database, `chatlog.db`, is still written, and attn still reads chats only from it.

With the switch on, a message or a piece of an answer goes this way:

```mermaid
sequenceDiagram
  participant C as Chat
  participant L as chatlog.db
  participant S as Session thread
  participant F as chat-sessions/CHAT.db
  C->>L: change rows, not committed yet
  L->>S: the rows that changed
  S->>F: one commit
  F-->>S: stored
  S-->>L: go on
  L->>L: commit
```

If the session refuses the change, neither file has it, and the chat pauses as it does when the database fails. If the daemon dies between the two commits, the session is one change ahead. The next change notices that and makes the session anew from `chatlog.db`. The same rule makes the session of a chat that is older than the switch.

While an answer is being written, its row is replaced again and again. When the run ends, its rows become permanent entries. Going back in a chat adds newer copies of the rows that it changes, and the newest one counts.

What it costs, on one Linux desktop that other work also used. Each batch is one piece of a streamed answer; the ranges are over five rounds:

| | Switch off | Switch on |
|---|---|---|
| CPU for a batch, 1 chat | 82 to 127 µs | 241 to 491 µs |
| CPU for a batch, 8 chats at once | 78 to 113 µs | 183 to 328 µs |
| Idle daemon with 10 chats | 3.6 ms/s | 2.8 ms/s, within the noise |

Two limits hold while the switch is on. A session file that is too damaged to open stops its chat from saving until the file is deleted or the switch is off. One chat that writes without a pause can grow the file's write-ahead log to 60 MB, because the disk is synced beside the writer and not in its way. A later step has to bound that before the switch goes on for everyone.
