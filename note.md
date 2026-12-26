When a module's data cannot be saved, attn now refuses the change and says why. Before, it answered that the write had worked, showed the new value until the next restart, and then went back to the old one.

A module keeps named values at the home, and its `module.toml` says which of them are saved to disk. Two things could lose a value without a word:

| What happened | Before | Now |
| --- | --- | --- |
| The disk refuses a write | "Changed", a line in the log, the old value after a restart | The change is refused, and the value stays what the file holds |
| A module's program changes several saved values at once and one write fails | Some are saved, some are not | All are saved, or none |
| A new version starts to save a value that so far lived only in memory | The value was never written, and a restart lost it | The value is written before the new version runs |

Here a new version of a module starts to save `draft`, while its folder of saved data is read-only. The version is refused, and the one before keeps running with its values:

```
$ attn module push ./journaltest
module push: Could not save "draft" in Journal test. Permission denied. The running version stays.

$ attn module data get journaltest '["draft"]' --json
{ "module": "journaltest", "path": ["draft"], "value": 11 }
```

The order of a new version matters. Its script is checked first, so a version that is refused for its script leaves nothing on disk:

```mermaid
sequenceDiagram
    participant A as attn module push
    participant S as Module store
    participant H as Values at the home
    participant D as Saved files
    A->>S: new version
    S->>S: check its script
    S->>H: this version is about to run
    H->>D: write each value it saves and no file holds
    alt the write fails
        H-->>A: refused, the running version stays
    else all written
        S->>S: the new version runs
    end
```

A push, an edit of the module's folder, a copy and an undo all go through this step.

To save several values together, attn writes each new file beside the old one, then swaps them in, and puts the old ones back if a swap fails. A crash between two swaps can still leave part of the change on disk, as it could before.
