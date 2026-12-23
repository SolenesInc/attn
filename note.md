# attn downloads attnx and keeps it at the newest release

**Settings → Chat** now offers **Download** for attnx, behind `attnx_chat_enabled`, which is off by default. attn takes the latest release of SolenesInc/attnx, checks each archive against the digest that the release lists, and pins no version.

```mermaid
flowchart LR
  R[latest release<br>attnx.json] -->|version, protocol, digests| C{newer or different?}
  C -->|same| N[nothing]
  C -->|other protocol| K[keep the one there]
  C -->|yes| P[download, check, put in place]
  P --> A[new chats run it]
  O[open chat] -->|keeps its process| O
```

- attn looks when the daemon starts and every six hours, only while chats run the program that it downloaded. `attnx_chat_executable` and an attnx on the `PATH` still win, and attn does not touch them.
- It follows the latest release down too: a bad release is taken back by marking it as a pre-release on GitHub.
- The row shows the version of a program that attn downloaded, for every chat harness.
- **No release exists yet.** GitHub has had no macOS runner for attnx's CI all evening, and the release needs its builds. Until then the row says that attnx is not installed.

![Offered](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6d2960fd673b10c6bfc7250c0e671560d1b63ec5dab3d15a4688ca5b8e7beb54.png)
![After attn moved to 0.1.1 by itself](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bdc23691d957619fef149d843416ba52e270d2d13dac82b033e2f6e8c0e5d4e6.png)
![The open chat went on with its own process](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ae131678b7269517a4d1cb3b66bb9ab8246b4201c0389cf6de64fa34664b14d1.png)

The pictures are from a test instance with a stand-in release server and a scripted ChatGPT.

Two fixes come with it:

- **An ended ChatGPT sign-in had no Sign out** while attnx answered on another key (bug 7108822).
- **Claude's row showed its version line instead of "Not signed in"** since `e5f8ee8`. Claude now sends a message only when something is wrong.
