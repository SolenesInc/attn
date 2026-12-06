# Markdown

To show the user a markdown document, open it in a tile next to the current session. Edit the file instead of opening it again. To open the tile next to another session, add `--session <id>`. Outside attn, a seed id needs `--profile <name|id>` when several profiles exist.

A `.md` file inside your profile's Notebook opens in a live editor instead, where the user edits it with you. To write a document with the user, read `attn skill --reference notebook`.

`attn skill --reference showing` says what the tile renders and how to write a document a reader understands on the first read.

The user can mark up the document and send their notes to you as one message.

With the experimental setting views_enabled on, a document written in the view language opens as a view: attn draws its parts, and the user's answers come back to you as one message. `attn view guide` says how to write one.

## Opening a document

- `attn open <file.md|seed-id> [--json]`: show the user a markdown document or a seed in a tile
