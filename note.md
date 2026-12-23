# A new bot asks what it is for, on a card in its chat

A bot with no instructions now interviews the user in its own chat. The user says what the bot is for. The bot asks one question with choices, as a card in the chat, and ends its turn. In the turn after the answer it writes its description and instructions and starts on the job. All of it is behind `bots_enabled`.

![A new bot's question as a card in its chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1480fbda55d67fd70bcfd5f1cd0aa6f036a089a59d78c9d40cac76b29a2b1473.png)

![The bot after the answer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5272af096688385e0776b264660ceb3aea93819491f937abfe46f1cdf7df0731.png)

[The whole interview, recorded with a real agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/59e658729925d969f59e1b844cbfdd4d89b0de2dbffb739eabdab1b22cfa5dc9.mp4)

- **One ask, one answer.** The card and the Asks panel draw the same ask, and an answer in either place settles it. The answer is the user's entry in the chat and names the ask. The card shows it. A chat that has no card for the ask shows it as a message.
- **`ui.ask` works in any module.** A module's screen names an ask by its id, and the app draws it. It knows nothing of bots.
- **Writing in the chat instead also works.** The bot then withdraws the question, and its card becomes one line of text.
- **Only a bot's own chat interviews.** A routine's run does not, and a bot with instructions does not.

Trade-off: the phone app does not draw the card yet. It shows the card's text line, and the user answers from the asks there. A module screen on the phone that uses `ui.ask` shows the script error, as for `ui.logo`.
