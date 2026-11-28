A session that ends on its own (a clean exit, or an agent closing itself) now reads **closed by itself** in the Sessions view, its inspector, and `attn session show`/`list`, instead of naming its own label as if another session had closed it. New normal exits record "exited normally" rather than "Agent exited normally". User closes still read "closed by you", and a close by another session still names it.

![Sessions view on a named instance](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1de9e6d1b60d248a4f6f36938b97d11c2665df83b472c3171759c1cc4ec3e176.png)
