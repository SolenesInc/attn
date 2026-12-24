# Unsent ask answers and terminal annotations survive a crash or a lost connection

What you have written but not sent now stays, even when the app is killed in the middle of a word. This landed for the chat composer first. It now also covers the answer you are writing to an ask, with its files, and the marks and note you put on an agent's messages in a terminal.

Before, an ask's answer went to the daemon 0.4 seconds after you paused, so a crash inside that time lost the last words, and a file still uploading came back as failed. A note on an agent's message was lost the same way.

Now each change goes to a file on your machine first, and is sent to the daemon from there. The file goes away once the daemon has everything.

```mermaid
flowchart LR
    typing["You type, pick, mark or paste"] -->|every change| disk["This machine's disk"]
    disk -->|after a 0.4 s pause| daemon["Daemon: one drafts table"]
    daemon -->|has all of it| gone["The copy on disk goes"]
    disk -->|next launch or reconnect| typing
    daemon -->|every other window| other["Other windows and desktop apps"]
```

Here the app was killed with `kill -9` right after typing in the note and pasting a 40 MB file. After the relaunch, the note has its last words, and `trace.bin` reads "Attaching…" because its upload started again by itself:

![An ask with its note back and the file uploading again](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6cd9824e64e8319ea28718ada3694925a9204ee7e5ae7c54d8c895562af003eb.png)

The same kill while writing a note about an agent's message. The mark on "retry wrapper" and the note are both back:

![A terminal with its mark and note back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/71482d09b5769735ee5c53fbd8d8c34db5d135d95faeaadd12527c72a3fd9f91.png)

When an answer changed both here while offline and on another device, you get both: the other device's words, then yours. An answer that waits for its file still waits, and goes when the file has arrived after a reconnect.

## How it works

The chat composer, asks and terminal annotations now share one piece of code that writes to disk, sends, retries, and brings back what an earlier run of the app left. Each of the three only says what its content is and how to put it back. In the daemon they share one table and one command, in place of a table, commands and a save loop for each. Quick capture and the phone's chat prompt move to it next.

A file named by an answer can still be on its way. The daemon now says with the draft which of its files have arrived, so another window that shows the same answer never sends it without the file.

Upgrading moves the answers and annotations you have not sent into the new table. They go with their owner: an answer's draft when the ask is answered or closed, an annotation's when its session is deleted.

## Limits

- If two windows edit the same answer while offline and the app then crashes, only the copy written last comes back.
- Marks on a document are not covered. They save to the daemon as before.
- The words of a reply to an ask you already answered are not saved.
