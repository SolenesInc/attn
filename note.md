A worker's question now goes to its bot before it goes to you.

A worker is an agent that a bot started for a longer job. Until now, when a worker asked something, the question went straight into your queue and rang your phone, although its bot often knows the answer already. Now attn holds the question and gives it to the bot. You see nothing of it until the bot decides that it needs you.

```mermaid
sequenceDiagram
    participant W as Worker
    participant A as attn
    participant B as Bot
    participant U as You
    W->>A: asks a question
    A->>B: a note with the question and its choices
    alt the bot knows the answer
        B->>A: ask_answer, with a reason
        A->>W: the answer, in the bot's name
    else the bot passes it on, or ends its turn without a word, or cannot start
        A->>U: a card in the bot's chat, and one ring on the phone
        U->>A: your answer
        A->>W: the answer
        A->>B: the answer, so that the bot knows it too
    end
```

Say that you ask your bot to tidy a shop's website, and it starts a worker. The worker asks: "Keep the old price page?" You told the bot yesterday to drop it, so the bot answers "No" and gives that as its reason. The worker carries on, and you are not disturbed. If the bot does not know, the question appears as a card in the bot's chat, and your phone rings once.

A question cannot get stuck with a bot. A bot that ends its turn without answering, cannot start, or has reached its limit passes the question on by itself. attn keeps each step in its database, so a restart in between neither loses the question nor rings twice.

Only the bot that started a worker can answer or pass on its questions, with two new commands, `ask_answer` and `ask_pass`. attn refuses any other agent and says why. Two more things follow the same path:

- What a worker tells you with `tell` goes to its bot, not to you.
- A question can name a choice that the worker takes when no answer comes in time. That time now starts when you get the question, not while the bot still has it.

Questions from every other agent work as before.

Two things are left for later. The note that the bot reads does not name the question's subject yet. The recordings that compare attn with Claude's Agent SDK (`internal/sdkparity/corpus` and `docs/internal/sdk-contract/attn-chat.md`) still list five tools that run without a prompt, and there are now seven, so the weekly parity run will report that difference.
