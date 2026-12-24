# Quick Capture keeps what you write the way chats and asks do

Quick Capture was the last place with its own draft file and save loop. It now uses the shared one: every change goes to this Mac's disk at once, the daemon gets it from there, and the copy on disk goes away once the daemon has all of it.

```mermaid
flowchart LR
  P[Quick Capture panel] -->|every change| D[(drafts folder on this Mac)]
  D -->|0.4 s after the last change| H[(the daemon: one draft per profile)]
  H -->|another window or Mac changed it| P
  F[pasted and dropped files] -->|upload while you write| H
```

This is the panel after a crash. I froze the daemon, typed `, and this too`, pasted a picture and killed the app at once. The words and the picture came back at the next launch, and the upload went on.

![Quick Capture after a crash: the words and the pasted picture are back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d7264a0624b3e274e590257eb8e2fe56cbe532fe601dc48d6eae10c242411e3d.png)

What changes for you:

- You can write a capture with files while Attn has no connection. The files go up when it returns.
- A file starts to upload when you add it, not when you press Enter.
- The same draft shows on another Mac that uses the profile. If that Mac sends it while you are offline and still writing, your newer words stay, and the panel says so.
- The draft an earlier build kept is brought over once, with its files.

Files that go up with a draft now have one home, `uploads.rs`, for asks, chats and Quick Capture. A file the daemon refused keeps its copy on this machine, and the next launch tries it again.
