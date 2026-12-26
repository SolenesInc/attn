# A module whose command has no program no longer replaces the one that runs

A module can declare commands in its `module.toml`, and each command is run by one of the module's programs. attn used to accept a command that named no program. The module then ran, the command was listed, and every attempt to use it failed.

Now attn refuses that version when you push it or save it, says which command is unfinished, and keeps the version before running. A module's first version is held to the same rule: it does not run until the command is finished or removed. A save that is refused stays in the module's folder, so you can fix it there.

```text
$ attn module push ./unfinished
module push: module.toml: command.preview: program is required. Set program to a [program.<name>] with when = "on-call" or "always", or remove [command.preview]
```

```mermaid
flowchart LR
  new["A push or a save"] --> check{"Does each command name a program that takes calls?"}
  check -- yes --> runs["The new version runs"]
  check -- no --> stays["The version before runs on, and module show lists the problem"]
  stored["A version that ran before"] -- "restart, upgrade, undo" --> runs
```

The check is only on the way in. A module that an earlier attn already accepted keeps running after an upgrade, without the command that nothing runs, and going back to such a version with undo still works.

A module without commands is not affected. That includes one whose buttons are handled by its own Luau script. The module guide now says that a command requires a program, and its example is a whole command.
