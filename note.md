When you stop an agent's turn while attn is not running, attn now says so as soon as it is back. Before, the session could first come back as an agent waiting at its prompt, and only then as one whose turn was stopped.

After a start, attn learns what an agent is doing from two places. Its terminal says whether it works or rests. Its transcript, the file the agent writes its conversation to, says why it rests. Attn holds back every session's state until it has found the terminals again. It did not wait for the transcript, so it sometimes answered from the terminal alone.

Now each session also waits for the first read of its own transcript:

```mermaid
sequenceDiagram
    participant R as Recovery
    participant S as Session state
    participant T as Transcript reader
    R->>T: start reading
    R->>S: terminals found, stop holding back
    Note over S: before: answered here,<br/>"at its prompt"
    T->>S: turn stopped at 16:58, first read done
    Note over S: now: answers here,<br/>"turn stopped"
```

Until that read is done, the session shows the state it had when attn stopped. The other sessions and the rest of the start do not wait for it. If a transcript is not there yet, the first look counts as the read, so the session is not held for it.
