# Change a chat's model from the phone

The message box of a chat on the phone now shows which model answers next, such as "Opus 5.6 · high". Press it to pick another model, another effort, or another agent.

![The sheet, prototype beside the built screen, in every state](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dac0f9d4c715cbb1cd8ad09cc0da457a6b6ede6baaa7229fba185c20c7a124d2.png)

The sheet has a tab for each agent that is installed on the chat's machine. Mark a model and an effort, then press "Use …". Nothing changes before that press, so a stray tap cannot move a chat to another agent. The words you were writing stay in the box.

![Picking a Codex model in a Claude Code chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b3d82074696d125634de86719100accd7e37f5d2a32f02d2f54185fcad8ef785.mp4)

You can also pick while a reply runs. When the pick is another agent, the sheet says that the current one finishes its reply first, and the button already shows the new model.

![Picking while a reply runs](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d1cb099d2fa5540c2ebee59c3edde86d95cd04f63dc28b0ad7aad29f719ba2bb.mp4)

## Failures only say what happened

"Weekly limit reached until Sat 1:44 PM" no longer goes on to tell you to choose another model. The same advice is gone from the errors that your computer sends to the phone. The button is always there, so what to do next is up to you. The computer app keeps its own "Choose another model" button.

![Picking another agent after a limit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f963eb3e2186d2848c834e3223a69372c3d0c1539bdb985408d3564191d1480e.mp4)

## How it works

The phone keeps no list of models and no rule about who pays for them. It asks your computer, one agent at a time, so a slow agent delays only its own tab.

```mermaid
sequenceDiagram
  participant P as Phone
  participant C as Your computer
  participant M as The chat's machine
  P->>C: Which models can this chat use?
  C->>M: Models and sign-in state of one agent
  M-->>C: Stored list
  C-->>P: Models, grouped by who pays
  P->>C: Use this agent, model and effort
  C->>M: The same command the computer app sends
  M-->>P: The chat, with its new model
```

Opening a chat reads the stored list, only to show the model's name on the button. Opening the sheet also asks the agent for a new list, which shows the next time.

- An agent that is not signed in keeps its tab, which says "Sign in on your computer."
- When the machine is not connected, the sheet says so, and no pick waits for it to come back.
- The button needs an attn on your computer that has [the part that answers the phone](https://land-feed.caketroll.cloud/SolenesInc/attn/6161410). With an older one, the message box looks as before.
