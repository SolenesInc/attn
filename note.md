attn now runs on the same Rune that everyone else gets. Rune is the UI library that draws the app. Until today attn used its own copy with 174 of Rune's files changed, and each week those changes had to be carried across by hand. Every one of them is gone: the fixes and features attn needed were asked for upstream and built there, or attn learned to do without. The copy that is left holds upstream's code, our own tests, and one patched library, Luau, which runs tile scripts.

```mermaid
flowchart LR
  subgraph before["Before"]
    U1["Upstream Rune"] --> F1["attn's copy: 174 files changed"] --> A1["attn"]
  end
  subgraph after["Now"]
    U2["Upstream Rune"] --> F2["attn's copy: only its tests and patched Luau"] --> A2["attn"]
  end
```

The app also holds less memory after a busy moment. An animation needs a third copy of the window in memory, about 25 MiB on a large screen, and attn often kept that copy after things went quiet. Rune now lets go of it.

Some things look a little different. Notes, warnings and other alerts have a thinner bar and sit closer together, with Rune's own icons.

Before:

![An alert before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5748b2fb985c064667099537b149a529b51410436c1bee653aa050bac8e201ef.png)

After:

![An alert after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/080c101448ab3c2cef751aceca07dabf227c52dbd1063b1e10d1d557eb3d778e.png)

The arrow of a section that folds is smaller.

Before:

![Folding sections before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/654c3c857c903ba8303b0165dcfab82b9d0ebb48fb33df2a433764f0a2fa2b58.png)

After:

![Folding sections after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4d87e821f8a5e2fe73d79b5557377c3a97e46600fd4f10f0c5c6c98249629cd8.png)

You can now scroll what is behind an open card or menu without closing it.

A few habits of the old copy had to move into attn, so that nothing you do changes. Closing a comment box or the find bar near the end of a note leaves the note where it was. Dragging over the words of a chat you are not in still selects them, and does not put the keyboard in its message box. Pressing empty space beside a pinned delegation chain closes it and gives the keyboard back to the list you came from. A comment box with words in it still lets you press what is behind it.

Speed and memory, measured on one MacBook. Launch and memory of the two ran back to back on the same day:

| | attn before | attn now |
|---|---|---|
| Launch to first terminal | 522 ms | 435 ms |
| Memory with four quiet terminals | 112–137 MiB | 92–143 MiB |
| CPU while idle | 0.01% | 0.01% |

The next step is to stop keeping the copy at all: attn will use upstream's Rune directly and keep the patched Luau in its own repository.
