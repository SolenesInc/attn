# A bot's dots stay until it is done with your message

In a bot's own chat, three dots show that an answer comes. A bot often sends a first line, such as "I'll look in the letter", and works on. The dots went with that line. Now they move below it and stay until the bot is done.

Before, with the seconds above the message box:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8b165aaaf6fbb4a1c48db8224d5483dd76bdc36eb0bbbf5ff3b3dd22ca95baee.png)

Now, after the bot's first line. The seconds are gone from a bot's own chat:

![after, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c705f809f803da61e62b42aab4216c9cc7034b8dd4595ff03de019adc9956ea8.png)

![after, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b93df07bd7f0b9eb9d8a0a98b38022600b73da98ad14e4954a54ed5a8e944af4.png)

**When they show.** The dots mean that the bot works on something you wrote.

| What happens | In the chat |
| --- | --- |
| You write, and the bot works | dots below the last line |
| The bot sends a line and works on | dots below that line |
| The bot waits for your OK | "Needs your OK", no dots |
| attn starts a turn, such as with a routine's result | nothing, since the turn may end without a word |
| You write during that turn | dots |
| The bot stops | nothing |

The home already names the entry at which the open turn began, for the stop button. The app compares your newest message with it, so nothing new goes over the wire.

"Compacting" and what runs in the background still show above the message box, and the chats of all other agents keep "Working for 12s". A bot's chat no longer draws itself again every second for a clock.
