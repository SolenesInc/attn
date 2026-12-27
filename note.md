# A bot's message shows alone, and it always arrives

When a bot sends you a message, the chat now shows the message and nothing else. Before, a row for the sending itself stood above it, or the work row counted it as "1 other call".

Before:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2c2e171394dc1c231b943f3fa012bd24bfce218108db5cf8f8d7de34d517458d.png)

After, the same turn. The opened work row holds the two calls that did something, and its count names only them:

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1d82756e19522549f6441f9316b904c301f9bb8f6039dd487c315f779fbda917.png)

A message with no other work stands alone:

![alone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/30c1c68e6ab857ec63b9b690b7a88953bf61159723d3ef1a4db8bfe4f3bdb359.png)

If a message could not be sent, or waits for your answer, its row still shows, because then you need to see it. The transcript keeps every call.

## A message no longer gets lost between turns

A bot could send only while attn knew of a running turn. Codex can go on working by itself after its turn, and attn opens no turn for that, so the message was refused. The same happened after you pressed Stop.

Now the message goes into the chat as a small finished turn of its own:

```mermaid
flowchart TD
  S[The bot sends a message] --> Q{Is a turn running?}
  Q -- yes --> R[It joins that turn, as before]
  Q -- no --> A[It becomes a finished turn of its own]
  A --> U[The bot is marked unread and the phone rings once]
```

So the bot does not look busy, and the next turn cannot fold the message away. Here the bot told of a refund four seconds after its turn had ended. It is idle, and its row shows the news:

![unread](https://land-feed.caketroll.cloud/m/SolenesInc/attn/55d52a3e7243fc0ec1cff4208a5a911d46f6d6606c060fc86410cdc05f654af6.png)

If you have the chat open, nothing is marked, as with any reply.

One limit: when a message comes after you pressed Stop, the chat no longer offers Continue, because the stop is no longer the last thing in it.
