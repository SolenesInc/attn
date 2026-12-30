An agent can now hand files and folders to a module's commands by path alone, from the home machine or from an outpost, and attn routes the command to the machine that holds those files.

Before this change, attn recognized a file by guessing from field names (`path` and `machine`), and commands had no declared file or folder arguments. Now a module declares which command arguments, results, events, and screen subjects are files or folders in `module.toml` (`"file"`, `"folder"`, lists, tables, or optional). Everywhere inside attn—tile subjects, module data, command arguments, command results, events, and UI parts such as `ui.video` and `ui.dragFile`—a file or folder travels as one tagged value: `{"attn": "file", "path": "...", "machine": "..."}` (or `"folder"`), always carrying the machine's lasting id.

### How a path becomes a file value and routes a command

When a caller runs `attn module run` or `attn tile call` (or `attn module open --subject`), the caller still passes a plain path—relative to its own working directory, or `<machine>:<path>` for another machine. The daemon resolves the path on that machine, checks that it exists and matches the declared kind (`file` or `folder`), and rejects missing or wrong-kind paths before starting an on-call program.

By default, a command runs on the one machine shared by its tile's subject and its file/folder arguments; if they point to different machines, attn refuses the run unless the command sets `where` in `module.toml` (`"home"`, `"args.<name>"`, or `"subject"`). When a program writes a plain path in a command result, event, or module data, attn stamps it with the machine where that program ran. Commands without declared file or folder types skip the walk altogether.

The flow below traces an agent on an outpost handing a relative path to a command, and a `where = "home"` command combining a home clip with that outpost clip in one tile.

```mermaid
flowchart LR
  Caller["Agent on outpost<br/>runs command with 'queue.mp4'"]
  Resolve["Daemon resolves path on outpost<br/>checks file exists and tags machine id"]
  Route["Pick machine from files, subject, or where"]
  Program["Module program runs on chosen machine<br/>plain paths in output get stamped"]
  Tile["Tile screen reads tagged file values<br/>ui.video streams outpost clip directly"]

  Caller --> Resolve --> Route --> Program --> Tile
```

### Live check: home and outpost clips playing side by side

In a headless macOS VM paired with an outpost (`studio`), an outpost agent staged a clip by relative path (`queue.mp4`), and a home agent ran a `where = "home"` command handing a home clip (`handoff.mp4`) beside the outpost clip (`studio:.../queue.mp4`). Both clips stream and play together at 5.0 s inside one module tile, with no copy written to the home's file cache.

![Home and outpost clips playing side by side in one module tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dec4cc12ead5658ccc2e6ec77165e2fbb5f51ebcec873f2a0736aa49efebf4dd.png)

### Program output speed

Stamping skips commands whose declared output holds no file or folder type. Scrolling 5 × 200 pages of 200 × 8 rows through `examples/modules/table` (release `attnd` and `table.py`) shows no slowdown:

| Build | Median total (5 runs) | Throughput | Page p50 | Page p95 |
| --- | --- | --- | --- | --- |
| Before | 214.0 ms | 186,886 rows/s | 1.92 ms | 3.25 ms |
| After | 201.9 ms | 198,149 rows/s | 1.93 ms | 3.17 ms |

### Boundaries and trade-offs

- **No silent migration of old video tiles.** Existing experimental Video tiles saved the untagged subject shape and now display `Open this video again.` until reopened, rather than carrying legacy parsing forward.
- **Machine id changes.** When a machine's id changes, attn rekeys tagged values across tile subjects and saved module data (including split per-key files).
- **Inspecting routing.** `attn module show` now includes a `RUNS ON` column showing where each command runs, and `attn tile show` displays the subject's type when a screen declares one.
