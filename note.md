Opening a module screen or running a module command with a bare `~` folder path (such as `~` or `studio:~`) now resolves to that machine's home directory instead of failing as missing. Passing a file inside a paired outpost's synced Notebook folder to a module screen or command now keeps the file on that outpost instead of remapping it to the home machine.

### Bare `~` folder paths

Both the machine-path parser and caller-path check already accepted bare `~`, so `attn module open files browser --subject studio:~` and `{"folder": "~"}` reached the folder inspector with `"~"`. The home-folder expander (`from_home_folder`) previously only stripped `~/` prefixes, leaving bare `"~"` relative and causing `inspect_folder` to reject it with `there is no folder at ~ on <machine>`. Expanding bare `"~"` to the target machine's cleaned `HOME` directory fixes `~`, `home:~`, and `<outpost>:~` consistently with `~/...`.

### Outpost synced-Notebook files in module values

Every paired outpost keeps a synced copy of the profile's Notebook. Previously, resolving a module `file` value (`placed_file`) routed through `file_address`, which rewrites any path inside an outpost's synced Notebook copy to the home machine's Notebook copy. Folder resolution (`placed_folder`), by contrast, inspected the outpost directly.

How module `file` values and `attn open` route an outpost's synced-Notebook file:

```mermaid
flowchart LR
    M["Module file arg or subject<br/>studio:/outpost-nb/clip.mp4"] --> PF["placed_file"]
    PF --> AP["Address::Path on studio"]
    AP --> OP["studio open_path_here<br/>(checks own Notebook, other profiles, data_dir)"]
    OP --> OUT["Tagged file on studio<br/>(routes commands to studio)"]

    O["attn open<br/>on synced Notebook file"] --> PFO["place_for_open"]
    PFO --> FA["file_address<br/>(remaps synced Notebook to home)"]
    FA --> HOME["Opens home copy"]
```

Before this change, a module command given `studio:/outpost-nb/clip.mp4` silently ran on the home machine against the home's copy, failed as missing if a newly written file had not synced yet, or was refused as mixed machines when combined with a folder in the same outpost Notebook or another file on that outpost.

Module `file` resolution now opens `Address::Path` directly on the named host, where `open_path_here` validates the file on that machine while keeping profile Notebook isolation and `data_dir` protection. `attn open` (`open_in_chosen_tile`) continues to route through `file_address` so opening a synced Notebook file in the app keeps its existing behavior.
