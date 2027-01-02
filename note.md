# An agent's answer to you always opens a turn, even when the agent above writes at the same time

When you ask something of an agent that another agent started, its answer now always calls you. Before, the answer could stay silent for good if the agent above wrote to it while it was working on your question.

An agent that another one started is normally quiet. Its result goes to the agent above, so it opens a turn only when a person wrote what it answers. attn decided that from the agent's newest run alone. A message from above starts the next run the moment the first one ends, and attn can read that end and that start together:

```mermaid
sequenceDiagram
    participant You
    participant Above as Agent above
    participant Agent
    participant attn
    You->>Agent: are you sure?
    Above->>Agent: count again
    Agent->>attn: your answer is done, and the next run begins
    Note over attn: shows "working", no turn yet
    Agent->>attn: the next run is done
    Note over attn: before, judged only the last run, so stayed quiet
    Note over attn: now, judges both runs, so opens your turn
```

attn now looks at every run that ended since it last decided. After a restart it no longer remembers that point for an agent that was at work, so it uses when that agent's turn last opened or was put away. An answer that came later has not called you yet. An answer you already put away stays away.

One limit remains. In a rare mix of a switched harness, an idle compaction and a message from above, an agent can open one turn too many. That was preferred over losing one.

**A chat also survives a repeated message.** The attnx server may send the same item twice. When both copies of a message from another agent came in one read, such as after a restart, attn stopped the chat with "attn could not go on with this chat". It now shows the message once and goes on.
