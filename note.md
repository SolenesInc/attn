# attn's chats use the durable kernel from its own repository

attn keeps each chat in a session file. The code that writes those files safely, so that a chat survives a crash or a restart, is called the kernel. It used to live inside attnx, attn's own agent, although attn and attnx both depend on it. It now has a repository of its own, [tireless](https://github.com/SolenesInc/tireless), and attn takes it from there.

```mermaid
flowchart LR
  subgraph Before
    A1[attn] -->|pins| X1[attnx, with the kernel inside]
  end
  subgraph Now
    A2[attn] -->|pins| T[tireless]
    X2[attnx] -->|pins| T
  end
```

Nothing changes for a person who uses attn. Chats keep the same stored form, so no file is converted. Chats made by v0.20.0 and by the attn before this change were opened with the new build, and showed the same messages and state.

The kernel in tireless can also tell a program which parts of a session changed. attn does not use that yet, but the kernel keeps a small record for it on every write. A benchmark of a streaming answer found no slowdown. It would show one of about 10%, not one of a few percent.
