# Polish markdown Edit mode, single-file watch, finder focus, and `file_activity.profile_id`

Follow-up polish slice right after `e72320262`:

- **Headless pinned Edit sheet (`Sheet::headless`):** Pinned single-file `markdown` tiles in Edit mode drop the redundant `document.sheet.header` row while keeping their accessible label; the tile header owns title and controls.
- **Wide Mermaid diagrams in Edit mode:** Closed Mermaid fences pass `laid_out(..., None, Some(width))` and expand horizontally across `editor.page_width` (staying at `editor.width` when active right-margin cards are beside the text, and preserving `page_width` across note switches in `Surface::show`).
- **Unfocused folder editor finder focus:** Clicking `notebook.tile.<id>.search` on an unfocused folder editor tile focuses `notebook.finder.field` immediately (`query.focused = true` + `focus_when_shown`, `finder_takes_keyboard` in `activate_pressed`, and finder focus included in `tiles.area` memo reads).
- **Non-recursive single-file `fs_watch`:** Optional `path` on `FsWatchMessage`/`FsUnwatchMessage` watches a direct-child file non-recursively (`fsnotify` on parent dir only on Linux, 2-fd `kqueue` `EVFILT_VNODE` on macOS — zero recursive `FSEventStream` wakeups). Reuses an existing recursive root watcher when present, downgrades seamlessly on root unwatch, drops refs unconditionally on `fs_unwatch` (even after `notebook.root` changes), and counts `maxFsWatchers` by distinct roots.
- **Bounded per-file change tracking:** `attn-client` keeps `Facts::file_changes` root-only and tracks per-file deliveries in a bounded `FileChangeEvents` ring (`FILE_CHANGES_KEPT = 64`, `FILE_CHANGE_PATHS_CAP = 64`) so pinned external Edit tiles reload on target edits without unbounded map growth or sibling reloads; pinned Notebook tiles stay on the root counter so broken-link indicators and local images keep refreshing.
- **Schema-level `file_activity.profile_id`:** Migration `1796690550440126` rebuilds `file_activity` dynamically with `PRIMARY KEY (profile_id, host, path, source)`, restores `idx_file_activity_last_at` and both `machine_required_file_activity_*` triggers, and backfills from `sessions.profile_id`, canonicalized unique `notebook.root` folders (including default roots, symlinks, nested shared roots, and soft-deleted profiles), and sole-profile DBs. `Store.GetRecentFiles(profileID)` isolates strictly with `WHERE profile_id = ?`, `RecordFileActivity` ignores empty `ProfileID`, `Store.SessionProfileID` runs read-only under `RLock`, and `reactFileReports` loads `profileID` lazily only when edited files change.
- **Feature map & regression tests:** Synced `desktops.md`, `notebook.md`, and `markdown.md`; added migration, stepclock watcher, daemon single-file watch / profile isolation / outpost edit refusal, and native wire tests.

## Live proof (`nbux2` on Xvfb `:97`)

- `HEADLESS_CHECK=OK headers=[]`
- `HORIZONTAL_FLOWCHART_BOUNDS=[256, 269, 1628, 75]`
- `LIVE_RELOAD_CHECK=OK` (external append to pinned file outside Notebook)
- `IDLE_CPU_TICKS_DELTA=0` over 5 s
- `FINDER_STATES=['focused']` pressing search button on an unfocused folder editor tile

![Pinned external Edit-mode markdown tile with headless sheet and horizontal 1628x75 Mermaid flowchart](https://land-feed.caketroll.cloud/m/SolenesInc/attn/46215dbaa215740544e038335c9c0c26f1e64fcec3c0af58480e7c4102133ad2.png)

![Pinned external Edit-mode markdown tile after external edit live-reloaded via single-file watch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c27db0e1e58efdab7928a76e878d8ff7e3844715473cd162a4287ae77f808ce8.png)

![Unfocused folder editor tile search button focusing note finder immediately](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2aa2ce83aa93da28d82688ce4f6c7e109e50725cfd98ab68bc255f81508e9eac.png)
