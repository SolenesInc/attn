# A test of Attnx's key on an outpost no longer depends on speed

The test replaces the key at home and checks that a chat on an outpost goes on with the new one. It sent its second message as soon as the first answer was on the screen. The run ends a moment after that. On a slow machine the run was still open, so attn passed the words to the agent that was already running, which is what it does for every message during a run. No agent started with the new key, and the test waited for one until it gave up.

```mermaid
sequenceDiagram
    participant T as Test
    participant C as Chat on the outpost
    participant A as Attnx
    T->>C: hello
    A-->>C: the answer
    Note over T,C: before: the test went on here
    A-->>C: the run ends
    Note over T,C: now: it goes on here
    T->>C: new key, then "again"
    C->>A: starts again with the new key
```

attn itself did not change. A message that you send during a run still goes to the agent with the key it started with, and the chat takes the new key after that run.
