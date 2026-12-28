The native app's screenshot tour draws documents, notes and the Machines tile again. In a 1200x800 window the Machines tile now shows its content instead of an empty terminal:

![the Machines tile in a 1200x800 window](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5b607fd185be56a91a85debbc341a66d98d9ad93b82196a223eb9308a084d377.png)

Markdown tiles draw the same editor as the Notebook, which reads a note from disk through the daemon. The tour's scripted daemon now answers that read, and its scenes select and comment in the editor, so no picture stays on "Loading…". A tile docked off screen is focused first, which scrolls it into view as it does for a person.

A second picture taken from one window could lose letters. The cause was in the tour's capture, not the app: it made a new renderer for each picture after the glyph pages had been released. It now keeps them.

Nothing in the app changes.
