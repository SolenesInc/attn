Live docs (experimental) keep every text when one client joins two blocks while another client or an agent replaces one of them.

- **Join against Replace.** Enter then Backspace in one window, while an agent changed the same block, could cut half of the paragraph on disk. The join now carries what it merged, so both edits survive in the daemon, the app and the phone code. When the blocks can no longer be one, for example because one became a table, the join is undone and both blocks stay.
- **External rewrites.** Editing two separate blocks of a file no longer sends a replace for every untouched block between them, which overwrote edits made there at the same time.
- **Batches.** An edit inside a block that was inserted or replaced in the same batch no longer reaches other clients twice.
