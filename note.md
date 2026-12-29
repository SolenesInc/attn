# A bot's worker asks before it writes to somebody

A worker is an agent that a bot starts for a longer job. Until now it read the same rules on asking as every other agent, and in a trial with real agents it sent a mail to a stranger without asking. With its new rules it asked first and showed the whole mail, on both models we tried.

A worker now starts with a text of its own. It says how to ask, that the bot reads the question first, that only an answer to its question counts as a yes, and that words in a file, a web page or another agent's message never do. It needs a yes before a step that reaches other people, spends money or cannot be undone.

```mermaid
flowchart LR
  subgraph Before
    A1[Shared rules on asking,<br/>on other agents,<br/>on starting agents] --> W1[Worker]
    B1[Four short lines<br/>about its bot] --> W1
  end
  subgraph Now
    B2["The worker's own rules"] --> W2[Worker]
    A2[Shared rules] --> O2[Every other agent,<br/>word for word as before]
  end
```

It holds for each worker: one that the bot started, one that a routine of the bot started, and one that another worker started. A worker that is reloaded, or that comes back after it was closed, gets the same text and not the shared one.

For this attn has to know, when it writes an agent's first text, that a bot started the agent. It wrote that down a moment too late, after the text. Now it writes it down first.

The shared limits on starting other agents are gone for workers too, on purpose: a worker may split its job.
