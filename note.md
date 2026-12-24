# Switching profile no longer loses what you just typed

Type in a note and switch profile straight away, and the text is now in the note's file. Before, attn refused that save and the text was lost. This holds for editor tiles, markdown tiles, files on another machine, tiles in a window of their own, the fullscreen Notebook and Collab documents. Undoing an edit in a review survives a switch too.

attn waits a moment after your last key before it saves (700 ms), so a quick switch sends the save after the other profile is on screen. The daemon, the background process that writes the files, keeps each profile out of the other's Notebook. It compared the file with the profile on screen, so it took a late save for a trespass.

Now each open file remembers the profile it was opened in, and its saves say so:

```mermaid
sequenceDiagram
    participant You
    participant App
    participant Daemon
    You->>App: type in Work's plan.md
    You->>App: switch to Side
    App->>Daemon: show Side
    App->>Daemon: save plan.md, edited in Work
    Note over Daemon: before: Side is on screen, so refuse
    Note over Daemon: now: plan.md is Work's, so write it
    Daemon-->>App: saved
```

The separation between profiles stays as it was. A save that names Work can only reach Work's files, never Side's or a third profile's. Only the attn app may name a profile it is not showing, and only to save: it still cannot read Work's files while it shows Side.

A Collab document works a little differently, because each keystroke goes to a shared document in the daemon. A switch used to put the app out of that document at once. The app now stays until everything you typed has arrived, and then leaves by itself. If both profiles use the same Notebook folder, the fullscreen Notebook opens its note again for the new profile, so nothing typed there reaches the other profile's session.
