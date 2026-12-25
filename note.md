# A comment on selected text keeps all its words again, and hover waits work

These three faults came with last night's move of attn to the new version of Rune. No installed attn has them. Anyone who has run main since then may have met them.

## A mark past a key's name lost its last words

Select "Press Esc to close the list." in a document where `Esc` is written as code, and comment on it. attn saved the comment on "Press Esc to clo". The new Rune draws a key's name as a small keycap, with other characters than the ones in the file, and the two were counted as if they were the same. This happened in documents and in seeds, for names such as `Esc` and `Cmd+K`, and for `<kbd>`.

attn never asked for keycaps, so it now draws a key's name like any other code. I tried 43 kinds of Markdown in paragraphs, list items, table cells and headings, and only key names had the fault.

Marks that were already saved short are not changed.

## A wait for a resting pointer was over at once

- Dragging a tile over the sidebar switched to every desktop on the way, not only to the one you rested on for a third of a second.
- The card of an agent or a seed opened as soon as the pointer passed over its id in a document.

When attn asks Rune what is under the pointer, Rune gives the answer a clock that stands at 0. A wait that starts there looked finished as soon as the window had been open for longer than the wait. All such questions now go through one file, `reads.rs`, which gives the answer the right clock, and clippy refuses the direct way.

I also ran all the window tests with the clock an hour in. Without the fix, exactly the two tests of these waits fail that pass with it, and both now start with the window a minute open. Five others fail there with and without the fix, because the test tool compares two clocks that no longer start together.

## A diagram that cannot be drawn says so again

A Mermaid diagram that attn cannot draw shows its source. The line above it that says why was gone, and it is back, in the reading view and in the editor.
