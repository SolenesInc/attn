A chat now writes much less to the disk while its agent answers. Storing one line of an answer takes one write to the chat's log instead of four, and a long chat no longer makes the disk sync on almost every line. A person barely sees a difference; the machine does less work.

attn stores what an agent says as it arrives. Since chats store their work as tasks, attn made a new task for each line, started it, stored the line and ended the task: four writes. The task now stays while the agent's run is open and waits for the next line. While it waits it runs no timer, and attn may close the chat's file as before. The next line opens it again.

```mermaid
flowchart LR
    subgraph Before
        A[line arrives] --> B[make a task] --> C[start it] --> D[store the line] --> E[end the task]
    end
    subgraph Now
        F[line arrives] --> G[wake the task] --> H[store the line] --> I[wait for the next line]
        I --> F
    end
```

The second part is the chat's log file. New lines go to a log first, and from time to time attn moves them into the chat's main file, which makes the disk sync. The log can start over only when no new line came in during the move. In a long chat one always did, so the log kept growing and attn moved it again on nearly every line. Now, when lines came in during a move, the next line first waits a moment while the few that are left are moved. Then the log starts over.

| Test chat with a stand-in agent | Before this change | Now |
|---|---|---|
| Writes for one line of an answer | 2.2 to 4.0 | 0.7 to 1.0 |
| Disk syncs for 500 lines | 111 to 780 | 12 to 24 |
| Log after 60 rounds of tool use | 16.6 MB | 4.3 to 4.7 MB, 8.6 on a very busy machine |

The ranges come from runs on a machine that was more or less busy; on a busy one, several lines arrive together and share a write.

Only the chat's own reading waits for such a move. A message, a stop and every other chat go on. When attn is killed while an agent is silent, the run goes on in the next start, and that does not count as a crash of the run.

One cost stays: a line still writes about twice what it did before chats had tasks, because the task's own record is stored with it.
