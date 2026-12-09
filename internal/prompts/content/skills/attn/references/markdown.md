# Markdown

To show the user a markdown document, open it in a tile next to the current session. Edit the file instead of opening it again. To open the tile next to another session, add `--session <id>`. Outside attn, a seed id needs `--profile <name|id>` when several profiles exist.

Documents open in Read mode by default so the user can read and annotate them, including files inside your profile's Notebook. Pass `--edit` to open a plain markdown file in Edit mode on the home or an outpost, such as when writing a document together with the user (see `attn skill --reference notebook`). Opening a file whose tile is already open keeps the user's current mode unless `--read` or `--edit` is given.

`attn skill --reference showing` says what the tile renders and how to write a document a reader understands on the first read.

The user can mark up the document in either mode and send their notes to you as one message.

With the experimental setting views_enabled on, a document written in the view language opens as a view: attn draws its parts, and the user's answers come back to you as one message. `attn view guide` says how to write one.

## Opening a document

- `attn open <file.md|seed-id> [--read | --edit] [--json]`: show the user a markdown document or a seed in a tile
