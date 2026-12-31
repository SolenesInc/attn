An agent can no longer add a daemon command on the old error type.

Commands on the old type can fail with a bare sentence, which the caller sees as `unclassified` with no hint about what to do. Those commands are on a list, and a test checks that the list matches the code. That left a way around it: add the command to the code and to the list, and the test passes.

`land` now compares the list with the one on `main` and refuses any new name. Removing a name still passes, so the list can only shrink. An old command that gets a new name has to move to the new error type.

```
rustguards: rust/attnd/testdata/legacy_catalog_commands.txt: `reacts` is new here, and this list only shrinks; register the command with Features::catalog and return CommandError (rust/attnd/AGENTS.md, Adding a command)
```

The daemon's guidance for agents now says how to register a command and which error fits: `usage` for a caller's mistake, a refusal code when the caller can act on it, and `internal` only when attn itself failed. No tool checks that last choice.

The second commit shortens the browser card that agents read when they test the app. It had grown past its size limit, and the gate refused every landing that touched agent guidance.
