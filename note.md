A card above the phone's message box now says what the agent does. It says how long the agent has worked, how many calls it made since it last spoke, how many of them failed, what it thinks about and what it runs. The desktop has had this card for a while.

Before, the phone listed every call in the chat while the agent worked, so what the agent told you scrolled away. It said nothing at all about commands that ran in the background.

The same running turn before, now, and on the desktop:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5e156b2a8b207e9256c825154ee24110f0123948094c9042951239393aff3a65.png)
![Now](https://land-feed.caketroll.cloud/m/SolenesInc/attn/395a7e6d297c44fd484e4affe6d7a3d4e83848aa84dca6cc26c6fba7c6c47b11.png)
![Desktop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ba41ae4a66cee822f506c59414be3476ae50b137b8c395116788bd55c7f3c175.png)

A tap on the card puts those calls in the chat, and another tap folds them again. A call that needs you to know about it never folds: one that waits for your OK, one you refused, one that made a rule, and a subagent.

The card has a second line for commands and subagents that run in the background. It stays after the agent has finished its turn. A tap lists them, with the time each one started:

![A turn with two commands in the background, listed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/03f1d685408fb9b8119691b767ea2fb88dcb24025191afd284bc33b18f1eb99e.png)
![Only commands in the background](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6958296078725ac7947092aae0cf2e4074a59b03086eb6ef03f84f95d3829f1f.png)

The phone differs from the desktop in three places, because its screen is small:

- While the keyboard is up, the card keeps only its first line.
- While a call waits for your OK, the approval takes the card's place, and the chat shows the calls that led to it.
- In a bot's chat the hopping dots say that the bot works, instead of the card. A bot's chat shows nothing of the work in either app.

Each app works out for itself which calls fold into the card. To keep them equal, both read one file of sample chats, `live-work.json`, which says for each chat what the card must say and which rows leave the chat. A change to the rule in one app fails that app's test until both follow.

```mermaid
flowchart LR
  daemon[Daemon: rows and state of the chat] --> desk[Desktop: folds and counts]
  daemon --> phone[Phone: folds and counts]
  cases[live-work.json] -. checks .-> desk
  cases -. checks .-> phone
```

The card redraws once a second for the time, and nothing redraws while no turn runs.

This is the third of four landings that make a chat on the phone look like the one on the desktop.
