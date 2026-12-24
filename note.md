Quick Capture no longer loses words or files in three rare cases. Each follows an interrupted send, an interrupted upload, or two machines writing at once.

**Another device's words stay.** Suppose you send a Quick Capture on your laptop and the connection drops before the answer. Meanwhile you write a new one on your desktop. When the laptop came back, it asked whether its message had been sent, and then saved over the desktop's words. Now the laptop leaves the shared draft alone until it knows the answer:

```mermaid
stateDiagram-v2
    Writing --> Unanswered: Send
    Unanswered --> TheirsShown: it was sent
    Unanswered --> BothShown: it was not sent
    TheirsShown: Shows what the other device wrote
    BothShown: Shows both, the other device's first
    note right of Unanswered: reads and saves nothing of the shared draft
```

**Files stay with the message.** A Quick Capture gets a new identity when another machine already sent an earlier version of it. Its files still belonged to the first identity, so the daemon refused every later send. A file now goes with whichever capture names it, until one is sent with it.

**Large files finish.** A file over 512 KB goes up in parts. If the daemon stopped after it wrote the last part but before it closed the file, the app took the file for done and the daemon did not, so the send failed each time. The app now asks the daemon to close the file when it resumes. This also covers files on asks and pictures in chats.
