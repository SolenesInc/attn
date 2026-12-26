# Show a surface for one task

A surface is a tree of built-in UI nodes that attn draws in a tile beside your session, or beside a question in an ask. You describe the nodes in JSON, and attn handles layout, themes, keyboard navigation, typing, and sending the person's answers back to your inbox.

## When to use a surface, a module, or an ask

- **Surface** (`attn surface`): one task in this session — stepping through items one at a time, reviewing a table or facts, filling out a form, or streaming live status from a short script. Lives with your session and closes when your session closes.
- **Ask** (`attn ask`): a decision the person answers in their own time in the asks view (and on the phone). You can link a live surface from an ask with `[label](attn://surface/<id>)` to draw it beside the question.
- **Module** (`attn module`): persistent UI that belongs to the profile across sessions — a sidebar, a board with saved data, or a tool opened from the palette. Also a tile that no surface kind can draw, such as a key flow of attn's own UI to try or a small game: your Luau script draws the whole screen (`attn module guide luau`).

## Opening a surface from a file

Write a JSON file (one object with `title` and `nodes`, or JSON Lines with `{"nodes": [...]}` / `{"ops": [...]}`), then open it:

```sh
attn surface open review.surface.json
```

`attn surface open` opens the tile beside your session and prints its id (such as `sf-7k3f9m`) and address (`attn://surface/sf-7k3f9m`). Pass `--id sf-7k3f9m` to update that surface in place without opening a second tile. Outside attn (when attn is not running, or when opening a surface file outside an attn session), `attn surface open review.surface.json` prints the surface's plain form to standard output.

When a surface has no live script, attn sends the person's reply to your inbox and saves the latest reply for `attn surface read <id>`. Replies arrive when the person submits a `form`, finishes `steps`, or presses a button that declares an action such as `"actions": {"press": "publish"}`. Each reply includes `action` and `node_id` for the node that sent it, such as `{"action": "publish", "node_id": "send", "values": {"title": "Trip to Rome"}}`. A `steps` reply also includes `items`, with each item's verdict and values.

## Example: stepping through items one at a time (`steps`)

Use `steps` when the person should go through several items one by one with progress, keyboard shortcuts (`Enter` keeps and advances, `s` skips, `Left`/`Right` step, `1`–`9` pick choices, `e` edits a field), and a summary before sending:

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
        {"id": "tag", "k": "field", "p": {"label": "Release tag", "placeholder": "v2.4.0"}},
        {"id": "notify", "k": "check", "p": {"label": "Notify Slack", "checked": true}}
      ]
    }
  ]
}
```

## Checking and driving a surface

- `attn surface read <id>` — prints the plain form of the surface right now, plus any submitted answers. Also accepts `<module>/<surface>` or `--path <file>`.
- `attn surface shot <id|module/screen> [--to file.png]` — saves a PNG screenshot of a surface's or a module screen's tile, so you can inspect your layout. An open menu is not in the picture.
- `attn surface press <id|module/screen> <keys...>` — sends keys (`Right`, `Enter`, `s`, `1`, `Escape`, ...) or `--at x,y` / `--from x,y --to x,y` to test interactions, then take another `shot`.
- `attn surface ls` — lists open session surfaces in this profile.
- `attn surface close <id>` — closes the surface and its tile.

## Streaming from a live script

Pipe JSON Lines into `attn surface open` (with no file, or `-`) to drive a live surface and receive actions back on standard output:

- Write `{"hello": 1}` to hear `{"hello": 1, "version": 2, "kinds": [...]}`.
- Write `{"surface": "main", "nodes": [...]}` or `{"surface": "main", "ops": [...]}` to update the tree atomically.
- Read `{"call": "<run>", "command": "<action>", "args": {...}}` on each action, then write `{"done": "<run>", "outcome": "ok"}` (or `"refused"` with `"reason"`). When an agent acts, the action line also has `"agent": "Agent <name>"`. Without `"agent"`, the person acted.
- Read `{"closed": "<surface>"}` followed by EOF when the surface closes.
- If attn restarts while a stream is attached, the stream ends with EOF (without `{"closed": ...}`) and its tile is removed on startup.

## Linking a surface from an ask or a chat

Open the surface first with `attn surface open`, then link its address in the markdown of an ask or a chat message: `[inspect items](attn://surface/sf-7k3f9m)`. In an ask, the app draws the surface beside the questions, and the phone draws it with the text that links it. In a chat, the phone draws it with the message. When the person closes the surface's tile, the surface closes, unless an open ask links it: then it closes with that ask.
