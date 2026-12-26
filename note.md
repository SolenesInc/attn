# A connected phone shows a shell as soon as it leaves its ask

An ask can hold a shell, so the shell has no tile of its own and the phone leaves it out of its session list. When you show that shell as a tile on the computer, a phone that is already connected now lists it at once. Before, the phone kept the old list until something else changed, such as another session's state, an ask or a setting.

The home sends a phone a new session list only when it hears of a change that can affect the list. Moving a shell from an ask to a tile announces that the desktop's layout changed, and the phone side did not listen for that. Now it does.

```mermaid
sequenceDiagram
    participant C as Computer
    participant H as Home
    participant P as Phone
    C->>H: show the shell the ask holds
    H->>H: the ask lets go, a tile takes the shell
    H->>H: announce: layout changed
    Note over H: new: read the phone's session list again
    H->>P: session list, now with the shell
```

Other layout changes, such as splitting a tile, now also make the home read the list again for each connected phone. It sends the list only when the list differs from the last one it sent, and it reads nothing when no phone is connected.
