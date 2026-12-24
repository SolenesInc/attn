# A routine's start no longer clears a bot's question

A bot that asked you a question now keeps its "waiting for you" dot when one of its routines starts, also after the daemon restarts. And a bot whose first start failed, and then worked on Retry, no longer keeps that dot forever after a later routine's run does not start.

A bot waits for you for different reasons. It asked a question, its own chat ended in a failure, or a routine's run did not start. Only the last one is over when a routine starts well, so attn has to tell them apart. It did that with two things that were wrong:

- The reason for the wait was kept only in the daemon's memory. After a restart, a question looked like any other wait, and the next routine cleared it.
- A failed first start stays in the bot's chat after Retry works. attn read it as a failure that still stood, so no routine could end a later wait.

Now the line that a failed routine leaves in the bot's chat also stores whether it found the bot at rest. If it did, that run began the wait. When a routine starts well, attn reads that line back:

```mermaid
flowchart TD
  start[A routine's agent starts] --> waiting{Does the bot wait?}
  waiting -- no --> leave[Leave the bot as it is]
  waiting -- yes --> card{Did a run that did not start<br/>begin a wait?}
  card -- no --> leave
  card -- yes --> since{Since then, was anything said<br/>or did a run fail in the bot's chat?}
  since -- yes --> leave
  since -- no --> rest[The dot goes away]
```

For example, a bot asks "Which page first?" and waits. Its rent check then does not start, which leaves a line in the chat, but the bot was already waiting, so the line does not claim the wait. The daemon restarts, the next rent check starts well, and the question's dot stays.

Lines from before this change do not store who began the wait. A bot that waits because of one keeps its dot until you send it a message.
