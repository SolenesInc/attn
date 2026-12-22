# Markdown

To show the user a markdown document, open it in a tile next to the current session. Edit the file instead of opening it again. To open the tile next to another session, add `--session <id>`. Outside attn, a seed id needs `--profile <name|id>` when several profiles exist.

Documents open in a single rendered, editable tile on the home or an outpost in Solo mode by default, so the user can read, edit in place, refine selections, and batch annotations without switching modes. Starting Collab on any `.md` document connects it as a live co-written session (see `attn skill --reference notebook`).

`attn skill --reference showing` says what the tile renders and how to write a document a reader understands on the first read.

The user can mark up the document in place and send their notes to you as one message.

To show a form, items one by one, a table or live status, open a surface instead (`attn surface guide`), when the setting `surfaces_enabled` is on.

## Opening a document

- `attn open <file.md|seed-id> [--json]`: show the user a markdown document or a seed in a tile
