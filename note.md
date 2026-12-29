# A failed Attnx chat says how to go on, and Go never uses your balance unasked

When an Attnx chat fails because of its provider, the card in the chat now leads to that provider. Before, you had to find the right key or model yourself, and a chat on OpenCode Go could start to cost money without asking.

**A key that the provider refuses.** Press **Replace key** and paste a new one. The chat waits until you press **Retry**, and **Retry** shows only after the provider accepts a key. The clip shows the refused key, the hidden paste and the continued run.

![A refused key is replaced and the run retried](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e471be4c2a4e5192a2ea8b689d146ce36d545e204a9b0edfd96d4fe1c715f58d.mp4)

**Another model.** The card names the model that answers next, who pays and the price, before anything runs. **Send** on the card continues the failed run. Watch the composer: the new draft stays there.

![A run without credit continues on another model](https://land-feed.caketroll.cloud/m/SolenesInc/attn/04f3bef699864e7bca98eda517ccae127e37d0ff385cb225d6ef7ae9b03a42e0.mp4)

**OpenCode Go at its limit.** OpenCode can take the cost from your balance once Go is at its limit, if **Use balance** is on in OpenCode Console. When attn knows about the limit, it keeps your message in the composer and asks. **Send anyway** counts for that one message. The next message asks again.

![Send anyway uses the balance for one message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/111a38e89f250a8d8b6604b02cb2e031b97b8332129fac9a8bb84c2d0fdb99a7.mp4)

You can also change the model at that point, in the picker or with `/model`. The draft waits for Enter.

![Another model takes the draft instead](https://land-feed.caketroll.cloud/m/SolenesInc/attn/07051b3d0dcfc4d9b3b396b4de15510a8b2456df9502f68f689e09267a0f05a1.mp4)

The same question comes before a failed or stopped run continues at the limit:

```mermaid
flowchart TD
  A[You press Enter, or a failed or stopped run could continue] --> B{Go at a known limit?}
  B -- no --> C[Enter, Retry or Continue starts the run]
  B -- yes --> D[Nothing runs. attn asks]
  D -- Send anyway --> E[This run may use the balance]
  D -- Choose another model --> F[The model changes. Nothing is sent]
  D -- the limit resets --> G[The warning goes. Nothing is sent]
```

The daemon also refuses such a run, so a limit that the app has not heard of yet still stops the message. The question covers only a limit that attn knows before the run. When Go reaches its limit in the middle of a run, OpenCode can use the balance for the rest of it, and attn shows the amount under the answer.

One change is for people who work on attn: a `drive-attn` run with `--display` now takes an X display number that nothing uses. On Arch it took over the desktop's `:0`, and new X11 apps could not open afterwards.
