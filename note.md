# A chat can live in its own file, without the shared chat log

Set `ATTN_CHATS_IN_SESSIONS=1` for a daemon, and it no longer makes or opens `chatlog.db`, the one SQLite file that holds every chat. Each chat lives in a file of its own, called a session, and everything attn shows of the chat is read from there. The switch is internal. Without it nothing changes.

Until now the switch kept each chat in both places, to compare them. This landing makes the session enough on its own.

```mermaid
flowchart LR
  A[Agent's output] --> C[Chat]
  C -->|switch off| L[(chatlog.db<br/>every chat)]
  C -->|switch on| T[One thread<br/>with an index of each open chat]
  T --> S1[(chat-sessions/a.db)]
  T --> S2[(chat-sessions/b.db)]
  T --> H[(chat-holders.db)]
  T --> R[Timeline, phone, transcript]
```

## How it works

Opening a chat builds a small index in memory. It says where each row is, not what the row holds. A page of the chat finds its rows there and reads only those from the file.

An answer that is still being written stores only the words that were added. In `chatlog.db` each new line writes the whole answer again. This is a 30 second answer at 46 lines a second, on a Linux desktop:

| | chatlog.db | session |
|---|---|---|
| CPU | 1,070 ms | 410 ms |
| Written | 112.5 MB | 19.8 MB |

The price is the opening: 5 ms for a chat of 1,000 rows, 35 ms for 10,000 and 310 ms for 100,000, where `chatlog.db` needs 0.3 ms.

Attn runs all day, so an open chat must not hold memory for nothing. At most 16 chats stay open, and a Claude Code or attnx chat closes its file when it comes to rest. 16 chats of 10,000 rows hold 50 MB while open and 0.4 MB at rest.

## Which chat has this conversation?

A terminal and a chat must never open the same conversation of an agent. No single chat can answer that for the others, so `chat-holders.db` lists which chats may hold which conversation. A chat is listed before it takes a conversation. Who asks then looks in the chat itself, so an old line in the list does no harm.

## What does not work yet with the switch on

- Chats from before show as empty, until a later change converts them.
- Nothing copies sessions yet. A backup leaves the chats out and logs an error, and moving the home to another machine is refused.
- One thread has every session, so a very large chat that opens holds up the others for a moment.
