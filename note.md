On the phone, Back now leaves the chat that a question opened with one press, and the pages under that chat are hidden again.

When you tap a question's notification, the phone opens the question's page. If the question is a bot's, that page hands over to the bot's chat, at the question's card. Two things went wrong there:

- **Back led into the same chat.** The question's page stayed alive while it slid out, and opened the chat again when anything changed on the computer. It now hands over once.
- **The pages under the chat stayed drawn**, until the app started again. The stack of pages hides a covered page once the slide has ended. A page that was replaced before its slide began never moved, so its end was never reported, and the stack waited for good.

```mermaid
sequenceDiagram
  participant N as Notification
  participant S as Stack of pages
  N->>S: opens the question's page
  S->>S: the page waits at the right edge
  N->>S: replaced by the bot's chat
  Note over S: before: waits for a slide that never starts,<br/>so covered pages stay drawn
  Note over S: now: the replaced page goes at once,<br/>and covered pages hide when the chat has arrived
```

The second fix is in our patch of the UI library's `StackSlide`. Each has a test in `Bots.play.test.ts` that fails without it. I also followed it on an Android emulator, together with the bot's details that come next: covered pages report an opacity of 0 again.
