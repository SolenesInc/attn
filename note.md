An Attnx chat that goes back can now keep a summary of the turns that leave, written by its own agent, as a Claude Code chat can.

Since [the last landing](https://land-feed.caketroll.cloud/SolenesInc/attn/300785b), an Attnx chat can go back to an earlier message. The agent then knows nothing of the turns that left. With "Keep a summary", attn first asks the agent to write down what happened in them, and gives that text to the agent that goes on.

```mermaid
sequenceDiagram
  participant Person
  participant attn
  participant attnx
  Person->>attn: Keep a summary
  attn->>attnx: askBeside: write a handover note
  attnx-->>attn: beside: the note
  Note over attnx: stores neither the question nor the answer
  Person->>attn: sends the changed message, with the note
  attn->>attnx: open an earlier position (fork)
  attn->>attnx: submit: the note, then the message
```

attnx answers from all that the conversation holds, runs no tool for it, and stores nothing of it, so the chat and its later turns show no trace of the question.

It needs an attnx newer than 0.1.7, which has no release yet. With 0.1.7 the summary ends with a reason:

> this attnx is too old to write a summary, so it needs an update

`chat_go_back_enabled` is still off by default.

**What was tried.** A real attnx built from its main branch wrote a summary in a chat on a test instance, against a scripted model service. The request held all three messages, the chat got no new row, and no later request held the question.

**Known gap.** What the question costs reaches attn's analytics, but not the usage that the chat shows.
