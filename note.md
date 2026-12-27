On the phone, you can now take the files back while the agent is still working. This is part of going back in a chat, which stays behind its experimental setting, off by default.

The phone counted the changed files once, when you chose the message. If the agent had written nothing yet, the count was zero, so the control for the files did not appear, even after the agent went on to write some.

Now the card says "Files stay" without a number while the agent works, because the number may still change. Tap it and it says "Files go back". When the agent stops, the phone counts again and shows the real number.

```mermaid
stateDiagram-v2
  state "Files stay / Files go back" as Working
  state "3 files stay / 3 files go back" as Counted
  state "No control" as None
  [*] --> Working: chosen while the agent works
  Working --> Counted: the agent stops, files changed
  Working --> None: no file changed and you did not tap
```

A choice that you made stays on the card even when the count is zero, so the card always says what the send will do.

The desktop already did this while the agent works.
