# Attnx: see what your OpenCode balance paid, and four fixes in the model picker

Behind the experimental setting **Attnx chats**.

## What the balance paid

An OpenCode key can have a Go plan and a balance. When Go reaches its limit and **Use balance** is on at OpenCode, the next calls cost money. attn now says so under the answer:

> OpenCode paid this answer from your balance: $0.04. Go is at its limit, and Use balance is on in OpenCode Console.

attn adds up the calls that the balance paid while the answer is being written, and saves the sum in the same step as its place in Attnx's output. A restart of the daemon in the middle neither loses a payment nor counts it twice.

```mermaid
sequenceDiagram
    participant X as Attnx
    participant D as attn's daemon
    participant C as Chat
    X->>D: call 1, paid by Go
    X->>D: call 2, balance paid $0.016
    Note over D: the daemon restarts here,<br/>the sum was saved
    X->>D: call 3, balance paid $0.024
    X->>D: the run ends
    D->>C: answer, note "$0.04", end of the run
```

The daemon also tells the app since when a key is accepted or refused (`ChatConnection.since`). No screen shows it yet. The cards of failed chats will.

## The picker

If you press Enter before attn has read your connections, the picker now opens and says that it is reading. Before, you got the error "Could not send to the chat: Choose a model for this chat":

![The picker while the connections are read](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6c399a49b57d20db258df1dc777c7dea7991e058d0cfed906a65411ebf421c72.png)

During a search, the line of keys now says that Esc goes back, and it no longer offers Ctrl+E, which does nothing there:

![The keys during a search](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bf8ec7e23c2f68adf34f637752ef4c6391a95f13e5627d06c442079f39c771c9.png)

When a chat's model is on Go and the new key has no Go plan, pressing Enter again and again no longer moves the chat to a model that the balance pays for. You have to move to it first.

When Attnx still has to be downloaded, the line of keys no longer offers Ctrl+E either.
