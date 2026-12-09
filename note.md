Plain markdown tiles on both home and outposts now open in a single unified Notion-like editor with no `Read | Edit` split (and `--read` / `--edit` removed from `attn open`, while legacy persisted SQLite `tile_params` carrying `mode` are ignored on decode and dropped on write).

The remaining read-mode capabilities now live inside `notebook::editor` — hover `Copy code` (with a 2 s `Copied!` confirmation), collapsible `<details>` with persisted fold state and Find auto-expansion, image lightbox + hover `Edit image` + missing/blocked placeholders, inline links with hover tooltips and context menus, `ag-`/`s-` entity ID auto-links with hover cards (`⌘I` / `⌘L`), repeated heading slugs, virtualized unfocused vim reading keys (`j`/`k`/`Ctrl-d`/`Ctrl-u`/`gg`/`G`/`[[`/`]]`/`/`/`n`/`N`, `i` to focus, `Escape` to collapse selection then blur) — while keeping all writing features (`⌘K` Refine, suggestions, author review marks, live co-writing on home Notebook notes, annotations, and conflict recovery). External plain markdown tiles on both home and outposts share `desktop_tile_content`, `tile_documents_watch`, and hash-CAS `tile_document_write`; review documents, views, seeds, asks, and crew letters stay read-only.

![Unified markdown tile beside agent terminal](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b20c662f2476d6833b39761633e4c425ccfc6f0c8c0e5d46bf18cbc570d4342e.png)

![Expanded details disclosure with hover Edit control](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a393187dbc01d58e56f925becfbae06729eef588dc314d27b791790ad34ff3ae.png)

![Image lightbox opened from unified tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6b6808e211c46ba3f1ba1a088da929ff033e88311a66439fc84c299fd68d3163.png)

![Live Notebook note with annotation toolbar stacked above Refine](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d3e9cf7069d69fee45cad22067d20932b62b1ca65e75a24a2b3a3cd3575d2a8a.png)
