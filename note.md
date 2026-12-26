If an agent gives a command run its own id (`--run r-42`), it can ask again how that run ended without running it twice. Until now, an id that was still in use could be given to a different command, and attn answered with the first command's result: a call to `delete` could come back with the outcome of `send`, and `delete` never ran.

attn now refuses the second call at once:

```text
run r-42 was a run of command send of mail; give this run an id of its own
```

It already refused this after the first run had ended. The home looks for an open run with the id first and for a recorded one second, and only the second look compared the commands. Both compare now, so every way in gets the same answer: `attn module run`, `attn tile call` and a module's own screen.

```mermaid
flowchart TD
  call["call with --run r-42"] --> open{"is a run with this id open?"}
  open -- yes --> same1{"same command and module?"}
  open -- no --> saved{"is one recorded?"}
  saved -- yes --> same2{"same command and module?"}
  saved -- no --> new["start the run"]
  same1 -- yes --> wait["wait for that run's answer"]
  same1 -- "no (new check)" --> refuse["refuse"]
  same2 -- yes --> replay["return the recorded answer"]
  same2 -- no --> refuse
```

A retry of the same command still shares the one run. A command that only reads is not recorded, so once its run has ended, the same id runs it again. Each profile has its own ids. The help of both commands and the guide for module programs now say all of this.
