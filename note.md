A bot can now answer you with an emoji. When you write a plain "yes", "ok" or "thanks" to a bot, or press a choice on its question card, it puts one emoji on what you wrote instead of sending a line such as "On it".

A 👍 on a "yes" means that the bot is on it. The result, or a failure, still comes as a message.

The emoji sits on the lower right corner of your message. When you answered by pressing a choice, it sits on the corner of the card. Look at the 👍 under "yes" and on the first card:

![A chat with a bot on the computer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/83b3235a6f0d3f25cbdf0aa1f2099169776787ce0de6ac0c8c789b114a7faea5.png)

The phone shows the same. Here the bot answered "thanks" with a ❤️:

![The same chat on an Android phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8d1a53f833f4e58b29df60f9fed99e2cb6a26b744a000ce183976723a4653a41.png)

## How it works

```mermaid
sequenceDiagram
    participant U as You
    participant D as attn's daemon
    participant B as Bot
    U->>D: yes
    D->>B: the message, in a new turn
    B->>D: react 👍
    D->>D: keeps the emoji on your message
    D-->>U: draws it, on the computer and the phone
    Note over B,D: the turn ends without a message
    D->>D: the chat stays read, the phone does not ring
```

The bot has a new tool, `react`, beside `say`. It takes one emoji and always means your newest message in the turn that runs, so a bot cannot react to something old. It is refused when the turn holds no message of yours, as in a turn that attn started.

An emoji does not count as news. A turn in which the bot only reacts leaves the chat read, sends no push, and keeps the bot's last words on its row in the sidebar. A message that you have not read, or that you snoozed, keeps its mark.

Only the chat that you have with a bot has this. The runs of a routine, a bot's workers and every other chat are unchanged, and you cannot react to a bot. An older app or phone shows the chat without the emoji.
