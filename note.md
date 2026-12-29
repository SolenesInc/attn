# Your next message brings along one that the agent never read

When an agent failed to start, or stopped before it read your message, that message still looked sent. Only **Retry** sent it again, and Retry is gone. Now your next message takes it along.

For example, you write "fix the parser" while the agent cannot start. You fix the cause and write "go on". The agent now reads both, in that order. If you write "fix the parser" again instead, it reads it once.

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Agent
    You->>attn: fix the parser
    attn--xAgent: does not start
    You->>attn: go on
    attn->>Agent: fix the parser
    attn->>Agent: go on
```

When two starts fail one after the other, both messages are kept. Before, only the newer one was sent again.

One gap remains: if another agent's message starts a run in between, your unread message does not go out by itself.

## The provider keeps its name in the composer

The composer showed "OpenCode Go limit" when OpenCode Go was at its limit, as if that were another provider. The name now stays, and the problem follows it.

Before the limit:

![OpenCode Go](https://land-feed.caketroll.cloud/m/SolenesInc/attn/85c360439302a15ff6325222ccc6e5816d0f45d2c7ab8b5b54f3ca7a6f05dcbd.png)

At the limit:

![OpenCode Go at its limit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/18b17c7630fa52a7f001e93a0585533b75b0f3280810a2da2b40b0a15cbb598e.png)

A refused key now also says whose it is:

![Refused key](https://land-feed.caketroll.cloud/m/SolenesInc/attn/455cf9db33d99bf31c6c756dab15ed02425b1f185cb810c6ed1dbeb0f4d1e5cc.png)

## The phone offers Continue only after you stopped a run

After a run that failed, send a message instead, as on the desktop.
