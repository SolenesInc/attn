# Show a surface for one task

A surface is a tree of built-in UI nodes described in JSON. attn draws it in a tile beside your session or beside a question in an ask, handles layout, themes, and keyboard navigation, and sends the person's replies back to you.

## Session surface, module screen, or ask

- **Session surface** (`attn surface`): one task owned by your session (stepping through items one by one, a form, a table, facts, media, or live status from a script). Lives in memory and closes when your session closes, when `attn surface close <id>` runs, or when its tile closes (unless an open ask links it, in which case it closes with the ask).
- **Module screen** (`attn module`): persistent UI owned by the profile across sessions — a sidebar, a board with saved data, a file opener, or a custom Luau tile (`attn module guide`). Drawn either by Luau or by a module program writing surface data (`attn module guide surface`).
- **Ask** (`attn ask`): a decision the person answers in their own time in the Asks view or on the phone. Link a live session surface with `[label](attn://surface/<id>)` to show it beside the question.

## Open a session surface from a file

Write a JSON file (one object with `title` and `nodes`, or JSON Lines with `{"nodes": [...]}` or `{"ops": [...]}`) and open it:

```sh
attn surface open review.surface.json
```

`attn surface open` opens a tile beside your session and prints its id (such as `sf-7k3f9m`) and address (`attn://surface/sf-7k3f9m`). Pass `--id sf-7k3f9m` to update it in place without opening a second tile. Outside attn (when attn is not running or with no calling session), `attn surface open <file>` prints the surface's plain text to stdout.

Without a live script stream, attn sends replies to your session's inbox and keeps the latest reply for `attn surface read <id>`. Replies fire when the person submits a `form`, finishes `steps`, or presses a button with an action such as `"actions": {"press": "publish"}`. Each reply includes `action` and `node_id` (for example `{"action": "publish", "node_id": "send", "values": {"title": "Trip to Rome"}}`); `steps` also includes `items` with each item's verdict and values.

## Example: step through items (`steps`)

Use `steps` when the person reviews items one at a time (`Enter` keeps and advances, `s` skips, `Left`/`Right` step, `1`–`9` pick choices, `e` edits a field, then a summary before sending):

```json
{
  "title": "Review release items",
  "nodes": [
    {
      "id": "review",
      "k": "steps",
      "p": {"submit": "Send decisions"},
      "c": [
        {
          "id": "item-1",
          "k": "col",
          "p": {"head": "1. Retry uploads on 503"},
          "c": [
            {"id": "item-1.facts", "k": "facts", "p": {"rows": [["File", "upload.go"], ["Risk", "Low"]]}},
            {"id": "item-1.pick", "k": "choice", "p": {"label": "Ship in 2.4?", "options": ["Include", "Defer"], "recommended": "Include"}},
            {"id": "item-1.note", "k": "field", "p": {"label": "Note", "placeholder": "Optional note"}}
          ]
        },
        {
          "id": "item-2",
          "k": "col",
          "p": {"head": "2. Drop legacy v1 endpoint"},
          "c": [
            {"id": "item-2.facts", "k": "facts", "p": {"rows": [["File", "api.go"], ["Risk", "High"]]}},
            {"id": "item-2.pick", "k": "choice", "p": {"label": "Ship in 2.4?", "options": ["Include", "Defer"], "recommended": "Defer"}},
            {"id": "item-2.note", "k": "field", "p": {"label": "Note", "placeholder": "Optional note"}}
          ]
        }
      ]
    }
  ]
}
```

## Example: a form

```json
{
  "title": "Deploy settings",
  "nodes": [
    {
      "id": "deploy",
      "k": "form",
      "p": {"submit": "Submit"},
      "c": [
        {"id": "env", "k": "choice", "p": {"label": "Environment", "options": ["staging", "production"], "recommended": "staging"}},
        {"id": "tag", "k": "field", "p": {"label": "Release tag", "placeholder": "v2.4.0", "required": true}},
        {"id": "retries", "k": "field", "p": {"label": "Retries", "type": "integer", "min": 0, "max": 5}},
        {"id": "notify", "k": "check", "p": {"label": "Notify Slack", "checked": true}}
      ]
    }
  ]
}
```

## Target names and commands

A session surface is named by its id (`sf-7k3f9m`). For a module whose surface data and screen have different names — for example module `notes`, data `[data.rows]`, and screen `[screen.board]` with `surface = "rows"` — `read` takes the data name while `shot` and `press` take the screen name:

- `attn surface read <id|module/data>` (or `--path <file>`) — prints the plain form and latest submitted reply (for example `notes/rows`).
- `attn surface shot <id|module/screen> [--to file.png]` — saves a PNG of the tile (for example `notes/board`). Open menus do not appear. Use `attn tile shot <tile>` to target one specific tile.
- `attn surface press <id|module/screen> <keys...>` — sends keys (`Right`, `Enter`, `s`, `1`, `Escape`, ...) or `--at x,y` / `--from x,y --to x,y` (for example `notes/board`). Use `attn tile press <tile>` for one specific tile.
- `attn surface ls` — lists live session surfaces in this profile (use `attn tile ls` for all tiles).
- `attn surface close <id>` — closes a session surface and removes its tile (use `attn tile close <tile>` for tiles).

## Stream from a live script

Pipe JSON Lines into `attn surface open` (no file, or `-`) to drive a live session surface and receive actions on stdout:

- Write `{"hello": 1}` to read `{"hello": 1, "version": 2, "kinds": [...]}`.
- Write `{"surface": "main", "nodes": [...]}` or `{"surface": "main", "ops": [...]}`. All valid operations in one frame apply together as one update; any invalid operation is skipped and reported by 0-based index (`op`) as `{"refused": {"surface": "main", "op": 1, "id": "...", "reason": "..."}}`.
- Read `{"run": "<run>", "command": "<action>", "args": {...}}` on each action, then write `{"run": "<run>", "outcome": "ok"}` (or `"refused"` with `"reason"`). When an agent acts, the line includes `"agent": "Agent <name>"`; without `"agent"`, the person acted.
- Read `{"closed": "<surface>"}` then EOF when the surface closes. If attn restarts while streaming, stdout ends with EOF (no `closed` line) and the orphan tile is removed on startup.

## Link a surface from an ask or chat

Open the surface first, then link `[inspect items](attn://surface/sf-7k3f9m)` in an ask or chat message. In an ask, the desktop app shows it beside the questions and the phone shows it inline. Closing the tile leaves the surface alive while an open ask links it; it closes when that ask closes.
