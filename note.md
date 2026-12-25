# An editor tile that returns to an outpost's file shows its current text

An editor tile can show a file that lives on an outpost. When you opened another file in that tile and went back before the other one had loaded, the tile kept the first file's old text, also when the file had changed meanwhile. It stayed old until the next change.

The home remembers which version of a document it sent each app, so that it sends nothing twice. It counted the versions from one again each time a tile took the document up, and so the new first version looked like the one it had sent before.

```mermaid
sequenceDiagram
  participant App
  participant Home
  participant Outpost
  App->>Home: show notes.md
  Outpost->>Home: notes.md, reading 1
  Home->>App: notes.md, reading 1
  App->>Home: show slow.md (still loading)
  Note over Outpost: notes.md changes
  App->>Home: show notes.md again
  Outpost->>Home: notes.md, reading 1 of a new count
  Note over Home: before: "sent already", nothing goes out
  Home->>App: now: notes.md with its new text
```

The home now forgets what it sent of a document as soon as no app shows it.
