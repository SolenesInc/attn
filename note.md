When a chat moves to another agent program after attn died halfway, attn ends the program that was left running and deletes the folder with its journal. That folder now stays gone. Before, it came back holding one file, and nothing ever deleted it.

The folder has two writers. attn runs each program under a small process of its own, the harness host, which outlives attn and keeps the journal. The host answers "stop" as soon as it has sent the signal. attn then deleted the folder, the program ended a moment later, and the host wrote down how it ended, which made the folder again.

```mermaid
sequenceDiagram
    participant A as attn
    participant H as Harness host
    participant P as Program
    Note over A,P: Before
    A->>H: stop
    H->>P: SIGTERM
    H-->>A: done
    A->>A: delete the folder
    P-->>H: ends
    H->>H: write how it ended (folder is back)
    Note over A,P: Now
    A->>H: stop, and discard the folder
    H->>P: SIGTERM
    H-->>A: done
    P-->>H: ends
    H->>H: write how it ended, then delete the folder
```

Only the host deletes the folder of a program it still runs. attn deletes one itself when the host is gone or no longer knows the program. Waiting for the program inside the switch was the other way, but a program may take 10 seconds to end, and the switch would take as long.

A program that started while the chat log could not be written had a similar leak: attn stopped it and left its folder, journal included. That folder goes the same way now.

A host that was already running before this change does not know the new word, so a program it still runs leaves its folder, now with the journal in it.

The play tests of the chats also had a fault of their own, fixed here: a play could panic as it ended when a program had started and ended unread.
