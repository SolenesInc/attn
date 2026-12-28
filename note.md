When a bot hands parts of your request to other agents, its chat now shows them. The agents that a bot starts are its workers. They run without a tile and are in no sidebar, so until now you had to ask the bot how they were doing.

One line per request stands under the message in which the bot says that it started them. It has a dot for each worker, in the colour of that worker's state.

![Eight workers in one line under the bot's message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f69be49d94acbbc778a1545f6294c6e49083bc31558914aee9cc7c36ab2e7e91.png)

Press the line to see each worker with the last thing it said. When the bot answered a question for a worker, the question, the answer and the bot's reason stand under that worker. Press a worker to open it beside the chat.

![The opened line, with the answers that the bot gave](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a323ee8e5a8153040eb1721b52a6e1bcdb177ce817e290ffaed4b241886ec8ba.png)

A worker that waits for you shows its row even while the line is closed.

![One worker waits for the user](https://land-feed.caketroll.cloud/m/SolenesInc/attn/31b6345daafbed2c9af7d33658855bcb6cd719658df46fe347e74c3071d9106c.png)

Once every worker is over and you have read what the bot wrote about the last result, the line shrinks to a small one. If a worker starts again, the line is full again.

![The line after the request is over](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b43a91b96a962e1d023076403c4926950da12099bb49ea9e78e6d6c4941647bd.png)

```mermaid
stateDiagram-v2
  [*] --> Full: the first worker starts
  Full --> Shrunk: every worker is over, and you read what the bot wrote after the last result
  Shrunk --> Full: a worker comes back
```

The line is a screen of the built-in Bots module. It follows the seeds of the request, which are attn's records of each piece of work. The app normally knows only the open ones, so it now asks the home for a seed with everything below it, closed seeds too. Any module whose screen is about a seed reads the same facts: which seed it is part of, which agent works on it, why it was closed, the answers its agent got, and whether its result was told.

```mermaid
sequenceDiagram
  participant Line as The line in the chat
  participant App
  participant Home
  Line->>App: draws the workers of this request
  App->>Home: asks for the seed and all seeds below it
  Home-->>App: seeds, answers and results
  App-->>Line: new facts
  Note over App,Home: the app asks again when a worker starts, stops or closes its seed
```

Two boundaries. A line that you opened is closed again when you scroll far away and come back. The phone app does not show the line yet.
