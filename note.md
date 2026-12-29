# Agents and people run the same module commands, and a command only says whether it is read-only

A module's `module.toml` used to say who could run each command and write each piece of data (`allow`), and how much a command changed (`effect`: read, record or act). Both are gone. Now you and every agent can run every command of a module and write all its data. Data that a program draws a surface from still changes only through that program.

A command has one thing left to say: `read_only = true`, when it changes nothing outside the module's own screens.

```diff
 [command.selected]
-effect  = "read"
-allow   = ["person", "agent"]
+read_only = true
 program = "files"
```

What it decides:

| | `read_only = true` | without it |
|---|---|---|
| An agent's script that may only read and record (`attn_record`) | runs it | is refused, and the agent uses `attn_do` |
| attn keeps the run | no | yes, and never carries out the same run id twice |

`attn module show` says it in the same words:

```
commands:
  look: read_only, handled by files
  reply: handled by telegram
```

A program also no longer restarts when only a command changed. attn used to remember the old rules of each command for a running program, and that memory is gone too.

**A module that still has the old keys stops after this update.** Its saved data stays. `attn module ls` names the problem, but an open tile says only that the screen is not there:

![An open tile of a module with the old keys](https://land-feed.caketroll.cloud/m/SolenesInc/attn/734b939a55f3634f0f704991a56e904b14904ad5ba6d3d696ceea69545856ada.png)

To bring it back, take the old keys out: `attn module pull`, edit `module.toml`, `attn module push`. The programs start, the data is there, and the open tile draws again. Modules are still experimental, so attn does not convert old files.
