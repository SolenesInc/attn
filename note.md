The last two dialogs that drew themselves now go through the built-in module that draws dialogs: the one that restarts or reloads Codex, and the one that makes or edits a bed. If you changed that module, or picked another module's screen for dialogs, these two follow it too.

They look as before. On the left is the old drawing, on the right the new one.

![The Codex restart dialog before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a2ea4dd42e4a52fc2fa061973d7470e24f91d2edd9dc49f99d823d204afbe0c0.png)

![The Edit bed dialog before and after, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0fe571a772d956c2ac518388922fb016ea4e4e2aa904d73dcb2346aba9b976ff.png)

The bed dialog differs in four ways:

- An empty name is refused under the field, not at the bottom.
- Screen readers call the fields by their labels, such as "Name" instead of "Bed name".
- Cmd or Ctrl with Return in Repositories saves.
- When the home refuses to save, the keyboard stays in the field you were in.

![The New bed dialog refuses an empty name, before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bb3acf009b70150ee547bcfa02a0b1dd9cf2011aa26b0cdba391c05bd2564116.png)

## A module can ask for more

The body of `attn.dialog` takes any part of a surface that shows or asks something. `check(values, button)` runs for every button but Cancel, so **Later** below can be refused too. What you entered stays.

![A module's dialog with text, facts, a list, a choice, a check and a tall field, after a refusal](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b485289c25d288f7c2396f098cc647c5e1c461541c2a8bbf2feb9d694496480c.png)

## Surfaces, on the computer and the phone

- `lines` makes a field taller. On the phone it gets its own **Send** button, because Return adds a line.
- `items` is a new kind: a bordered list of things, each with a line of detail.
- Fields in a row share the width. Before, one field took the whole row, and a button after it had no width left. A field that has no room goes below.

![Rows with fields, a list and a tall field on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8147d60795053305b8ece0fbd60624b189eefc06a32b715d39d6901e756a0df3.png)

The Board still asks with its own popover before it deletes a board. The same script runs on the phone, where a module cannot open a dialog.

**Checked:** the app tests of the dialogs, beds and Codex, and live on a throwaway instance: making, renaming and removing a bed, reloading and restarting Codex, and a module's dialog with several parts. The phone's rows were checked on an Android emulator.
