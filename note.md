# A module's program no longer has to be a process at the home

Nothing works differently yet. A module can have a program, such as a script that reads a large table and hands its screen the rows. attn runs every program at the home, also when the tile shows a file on another machine. A later landing will run the program on the outpost that has the file. This one makes room for that.

Until now, the daemon's record of a running program was tied to a process of its own machine: its pid, its input pipe, and the way to wait for it and kill it. Those parts now sit in one type, `LocalProcess`. The rest of the daemon reads the program's lines, keeps its open runs and restarts it, and it asks that type only to write, end, wait and clean up.

```mermaid
flowchart LR
  runs["Lines, runs and state of a program"] --> process["ProgramProcess"]
  process --> local["LocalProcess: pid, input pipe, wait, kill"]
  process -. "a later landing" .-> channel["A channel to an outpost"]
```

The daemon also finds a program by its profile, module, name and now its machine. Every program names the home today. Log files, process records and notifications keep the names they had, so a program that outlives an update of attn is still found and ended.

The second commit renames one test. The test runner builds attn's module checker only for tests whose names start with `TestModules`, so that test failed when somebody ran it alone.
