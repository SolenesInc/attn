# A link in an ask opens where you can see it

An ask is not only drawn in the Asks panel. It is also a card in a chat, or part of a module's tile. A link pressed in such a card used to open as a tab of the Asks panel, even when the panel was closed. You pressed, and nothing seemed to happen.

Now the place you press decides where the link opens.

```mermaid
flowchart LR
  P[Link pressed in an ask] --> Q{Where is the ask drawn?}
  Q -->|Asks panel| T[A tab beside that ask]
  Q -->|Module's tile| B[Beside that tile]
  Q -->|Chat card| D[On the desktop, like the chat's own links]
```

The second fix is about the same file or seed open beside two asks. attn keeps a drawn document so that it does not draw it again on every frame, and the links in it remember which ask they belong to. The kept drawing did not say which ask it was drawn for, so moving from one ask to the other kept the first ask's links.

For example, `notes.md` is open beside asks A and B, and you move from B to A and press a link in it:

| | Before | Now |
|---|---|---|
| The link opens | beside B, out of sight | beside A |
| If B has closed | nothing happens | beside A |

Drawings of a document are now kept under everything their links hold, through one helper, `memo_reading`. Seeds, document tiles and reviews use it too.
