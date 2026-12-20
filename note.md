Behind `modules_enabled`: a module's own data now reaches the Mac's screens, and a screen can write it. The thin Tasks module (`internal/modules/testdata/tasks`) is the first user: type a task into its field, press ✓ to complete it, and it survives a restart because the home saves `[data.*]` with `keep = true`. An agent adds one with `attn module data put tasks todo/<key> …` with no screen open; `done` is the person's only.

```mermaid
sequenceDiagram
  participant S as Tasks screen (Luau)
  participant A as Mac app
  participant H as Home (daemon)
  S->>A: attn.run("data.put", {path = "todo/<key>", value})
  A->>H: change_module_data (as the person)
  H-->>A: module_data_changed [todo, <key>]
  A-->>S: kept change at tasks.todo.<key>
```

The app keeps module data as a tree of shared maps, so one put copies only its path and the screen gets exactly that change, which Glance's nested inbox needs. Also fixes `ui.field` in the real app: pressing it never kept focus and typed text never showed, because the tile's cached elements ignored the fields' edits.

Recorded in the macOS VM: palette → typed tasks → completed one, then after quit and reopen.

![palette, add and complete](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bef595dfdec17eadebd6f1669841a4dfd408d25913ff3b55eba9ac8a5bac10e0.mp4)
![after quit and reopen](https://land-feed.caketroll.cloud/m/SolenesInc/attn/370a175f2f9412e4a1dea2fb35e636177c8cac875c083e75e7a617a08fe7c366.mp4)
