Three chat tests no longer turn main red now and then. Nothing in attn itself changed: the fault was in the scripted agent that stands in for Codex in the tests.

When you write to a chat whose agent is busy, attn offers your words to the running turn. The agent either takes them or leaves them to attn, which then sends them as a new prompt after the run. These tests script a run that leaves them.

The stand-in told the test that it had read the prompt, and only later marked the run as one that leaves such words to attn. Words that arrived in between were taken by the run, so attn correctly sent no new prompt, and the test waited a minute for it.

```mermaid
sequenceDiagram
  participant T as Test
  participant A as attn
  participant S as Codex stand-in
  A->>S: prompt that starts the run
  S-->>T: prompt read
  T->>A: more words for the busy chat
  A->>S: offer the words to the run
  Note over S: before: the run may not be marked yet, so it takes them
  Note over S: now: marked before the run starts, so it leaves them
  S-->>A: left to attn
  A->>S: the words as a new prompt, after the run
```

The stand-in now decides how a run answers before the run starts, for every script that has such an answer.

One of the tests had a second race. If an agent turns words away before it has said anything, attn offers them once more when the agent speaks. That is intended, but the test counts exactly one offer. It now waits until the run is visibly working before it writes, and still requires exactly one.
