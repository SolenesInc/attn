A chat now shows how much of your plan is left. Beside the context meter stands one small column for each usage limit, the shortest period first: two for a Claude plan, three for OpenCode Go.

The fill is how much of the limit is left. The line across the column is how much time is left until the reset. When the fill is below the line, you are using the limit faster than its period passes.

![The chat's message field with two limit columns beside the context figures](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4df3b6b1186eac2b34c683d8f449a7bb48d7eab379f70569eb7369dbf681c898.png)

Point at the columns, or reach them with Tab and press Space, and a card says the same in words. It also works out whether the limit lasts at this pace. Escape closes it and gives the keyboard back to the message field.

![The card above the message field, with a 5-hour and a weekly limit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a8663b264174c67312bad65cab840a2d28d5fa3cb102edb9073a752b6d2c3192.png)

On the phone the columns stand under the chat's title, and a tap opens the same card.

![The phone app's chat with the columns, and with the card open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f6c75a4ec0c9f64b1f1dacd8bf4d7ada2918544812057b9408e87bf503e06fcd.png)

**How it gets there.** The daemon asks the harness for the limits when a chat rests, at most every five minutes, and shares the answer with every chat on that account. Apps now get the whole list instead of only the weekly limit.

```mermaid
flowchart LR
  claude[Claude Code] --> daemon[Limits of the plan, in the daemon]
  go[OpenCode Go] --> daemon
  daemon --> file[File for the next daemon]
  daemon -->|list of limits| desktop[Desktop chat]
  daemon -->|list of limits| phone[Phone chat]
  daemon -->|weekly limit only| old[Older phone app]
```

**Boundaries**

- Nothing warns, pauses or picks another agent. The fill turns yellow at 70% used and red at 90%.
- A column goes when its period ends, until the harness reports the next one. With an API key, and in a bot's own chat, there are none.
- The card gives no pace in the first tenth of a period. Harnesses report whole percents, so an earlier guess could be off by more than 5 points.
- The window wakes only when a line moves by a pixel or a word changes. In one idle minute the app used 0.06 s of CPU with two limits shown and 0.12 s with none, so the limits add no cost we can measure.
- In a narrow tile the context bar goes first, then the model and permission names shorten. The context figures and the columns stay whole. In a 320 point window only the icon and the arrows of those two buttons remain.

![A chat in a window 320 points wide](https://land-feed.caketroll.cloud/m/SolenesInc/attn/efce822cd0cbba14d208c6c23a9abc878250729464b4e4af757d346460482143.png)

Codex chats follow in a landing of their own.
