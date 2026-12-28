When a chat runs on another machine and that machine drops out for a while, the chat's tree now works again as soon as the machine is back.

Before, this could go wrong in the desktop app. If you opened such a chat just as its machine went away, the branches button did nothing afterwards, and Edit and the arrows between versions were missing. If you looked at an older message meanwhile, the panel over the text field kept saying "Files stay: Studio is unreachable". On the desktop, only leaving the chat and coming back helped.

The app holds a copy of the chat, but asks the machine that runs it for two things: the tree, and what restoring files would change. It asked for both even while that machine could not be reached, and took "unreachable" as the final answer.

```mermaid
sequenceDiagram
  participant A as Desktop app
  participant H as Home
  participant O as Machine of the chat
  Note over O: goes away
  H->>A: the chat is no longer live
  Note over A: drops an answer that did not come,<br/>keeps a tree or file list it has
  Note over O: comes back
  A->>H: follow the chat again
  A->>H: read the tree, and the files of the place on screen
  H->>O: passes both on
  O->>A: tree and files
```

The phone had half of this fault. Its tree has a Retry button, but its line about files had none, so the phone now asks for the files again too.

The tree is still behind the experimental setting for going back in a chat, which is off by default.
