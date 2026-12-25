A crew member that you move from a terminal to a chat, or back, now gets its next session by itself.

You change a member with `attn crew set trellis --chat` and then run `attn crew apply trellis`. attn asks the running session for its letter, and says that filing it starts the next session. For a change of harness, such as Claude to Codex, that happened. For a change between terminal and chat on the same harness, filing the letter only closed the session. The letter was kept, but the member stayed asleep until somebody started it.

Two parts of the daemon asked whether the running session still fits the member's settings, and only one of them looked at terminal or chat. Both now ask the same question.

```mermaid
sequenceDiagram
    participant U as You
    participant D as Daemon
    participant M as Member (terminal)
    participant N as Next session (chat)
    U->>D: crew set trellis --chat, crew apply trellis
    D->>M: file your letter to move
    M->>D: letter
    D->>M: closes the session
    D->>N: starts it from the letter (new: before, nothing started)
```

The crew list now also shows such a change as pending until the letter is filed.
