If attn stops while you type in a document or convert one, the document is now right when attn starts again. Before, your last edit could appear twice, and a conversion could leave you with two files or a tile pointing at a file that was gone.

## Typing

attn keeps a document in two places: the file, and a history of its edits in its database. It writes the file first. A stop between the two left an edit in the file that the history did not know. The app then asked whether its edit had arrived, was told no, and sent it again. Typing " world" after "Hello" gave "Hello world world". The same happened in the body of a seed.

attn now notes the edit, with a fingerprint of the file it is about to make, before it writes the file. The diagram shows a stop right after the file is written.

```mermaid
sequenceDiagram
  participant App
  participant attn
  participant Database
  participant File
  App->>attn: add " world"
  attn->>Database: note the edit and the new file's fingerprint
  attn->>File: write "Hello world"
  Note over attn: stop, then start
  App->>attn: did my edit arrive?
  attn->>File: read
  attn->>Database: the fingerprint matches, so add the edit to the history
  attn->>App: yes
```

If the stop came before the file was written, the fingerprint does not match. attn drops the note, and the app's second try adds the edit once.

## Converting

Converting between Markdown and an attn doc writes the new file, removes the old one, moves the tiles that show it and forgets the old history. attn now saves a job for this before the first write, and the next start finishes what a stop cut short.

```mermaid
flowchart TD
  start[attn starts and finds the job] --> written{Was the new file written?}
  written -- no --> keep[Leave the document as it was]
  written -- yes --> old{Is the old file still there?}
  old -- no --> finish[Move the tiles and forget the old history]
  old -- yes --> same{Are both files as the conversion left them?}
  same -- yes --> remove[Remove the old file] --> finish
  same -- no --> both[Keep both files]
```

The last branch protects your work: if you changed either file after the stop, attn removes nothing.

## Limits

Each edit now makes one more small save in the database. A conversion is refused while attn cannot save jobs. If another program changes the file between the stop and the next time the document opens, the fingerprint no longer matches, and the last edit can still appear twice.
