# Every chat now lives in a file of its own

attn kept all chats in one database, `chatlog.db`. Each chat now has its own session file in the `chat-sessions` folder, in the storage that attnx's kernel already uses for branches. The first start after this update moves your chats there. You do nothing, and your chats look the same.

```mermaid
flowchart LR
  log[(chatlog.db)] -->|first start| conv[Converter]
  conv -->|each chat| s[(chat-sessions/&lt;chat&gt;.db)]
  conv -->|a chat it cannot read| mark[&lt;chat&gt;.unconverted]
  log -.->|renamed, unchanged| old[(chat-sessions/chatlog.db.converted-&lt;time&gt;)]
  mark -.->|read again at each start| old
  s --> d[Daemon]
```

**How long it takes.** A home with 12 chats and 3,800 rows converted in 0.25 s, and a made-up one with 160,000 rows in 3.2 s. If the start is cut off, the next one goes on and ends with the same files.

**When a chat cannot be read.** The other chats move and work. That chat says why it shows nothing, refuses new messages, and is tried again at each start. It never opens as an empty chat, so nothing can be written over it.

**The way back.** The old database keeps every row and its old layout. To return to an older attn, stop the daemon and move `chat-sessions/chatlog.db.converted-<time>` back to `chatlog.db` in the data folder. That attn then shows your chats as they were before the update, without what you wrote since.

**What stays behind.** Rows that an old go-back had set aside do not move. They stay in the old database, and the daemon's log counts them.

**Memory.** A chat's file closes once nothing has asked for it in 10 minutes, and the daemon gives the memory back. After an hour at rest, a daemon with 16 long chats held 32 MB on Linux, compared with 39 MB before this change. On a Mac it held 85 MB, compared with 55 MB: the chats are closed there too, but macOS leaves freed pages with the program. A closed chat of 10,000 rows opens again in 21 to 58 ms.

Backups, `attn db restore` and home moves now carry the folder. A home move that was rolled back used to leave the target without its own chats. It gives them back now.
