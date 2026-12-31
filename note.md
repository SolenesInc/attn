Cancelling or undoing a new text box on the Board now leaves an empty page clean and removable, and split module data now reloads empty objects and top-level removals the same way it was saved.

## Board new text cleanup

Previously, starting a new text box with `t` and closing it (with `Escape` or after typing) cleared the board's local placeholder entry (`mine[NEW_TEXT]`) without telling the incremental sync that the entry had been released. Because the placeholder is never stored on disk, the incremental sync skipped it and left an invisible, clickable item in the page's item list. On an empty added page, that hid "Remove this empty page", and clicking the same spot again with `t` saved a text item missing its `type` and position, displaying a "Cannot draw" error and losing the typed words.

Closing a new text box in `close_text` now marks the placeholder freed (`freed[NEW_TEXT] = true`), matching how completed writes release entries in `send`. The next incremental sync drops the placeholder from the page's items, order, and selection.

## Split module data folders

When a module declares a saved field with `split = true`, the store saves each top-level key as its own file inside a folder named after the field, and on load treats the folder's presence as an empty object (`{}`). Previously, saving neither created that folder when storing an empty `{}` before any keys existed nor removed it when removing the top-level field or replacing it with a non-object value. After a daemon restart or module reload, a saved `{}` disappeared and a removed top-level field came back as `{}`.

`Store::save` now keeps each split field's folder in sync with `Store::load_saved`:

- For a split object value, it creates the folder before replacing files and removes any folder it just created if staging or replacing fails.
- When a field is removed, replaced with a non-object, or saved whole (`split = false`), it removes the folder after file replacement and temporary-file cleanup succeed.
