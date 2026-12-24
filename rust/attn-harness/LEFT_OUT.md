# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. The adapters under `internal/harness/` are packages of their own and are not in this crate.

## All packages

- Go's tests that show wiring. The tests here compare values that Go prints (`internal/rustvalues`), hold Go's tables of cases, and start processes of their own.
- The words of Go's JSON reader. The words are serde's.
- A field whose name differs only in case, and `null` in place of a text or a number, in stored JSON. They are refused. attn writes neither.

## attention

- The local time zone in the attention log. Its times are in UTC.
- A name in the attention log that this build does not know. It reads as none.
- An empty launch, or an empty reader of the result, in `Facts`. They are the user, as every caller sets them.
- `Input`, which held one value. `excluded` takes it: whether the session is a shell.

## chatlog

- Contexts on the reads, the commits and a backup. A call runs to its end; a caller that wants to leave earlier wraps it in `ctx.wait`, which a backup does not allow. `wait` has its context.
- Go's words for a log whose path is a folder. The error says `make <path> private`.
- More than 4 reads at once. The next one waits for a reader.
- Bytes that are not UTF-8 in a stored text. They read as U+FFFD.
- The file mode of a log that is there already. It becomes 0600.

## harness

- `KeepsFailedStart`, which main got after the commit in `rust/converted.toml`. The catch-up brings it.
- The type of the commands that a machine can be sent (`protocol.Placed`), whose file is generated and not converted. `call_machine` takes the command's JSON, and nothing calls it before phase 2 of `s-ybcemz` converts the routing of commands.
- `ResolveTerminalFromEnv`, whose error is always nil. `terminal_from_env` answers the same.
- The HTTP header that `Authenticate` gets, which no harness reads.
- The rounding of a restored file's time to a microsecond. It has the clock's nanoseconds.
- The random name in the error of a temporary folder that cannot be made. The folder above it is named.
- `fs.FS` for the files of conversations. `ConversationFileSystem` opens one file and lists one folder, which is what walks it.

## headless

- A start without a limit. A program that does not start within a minute is given up (`START_DEADLINE`).
- The killing of a group whose future is dropped while its program starts. Only the program is killed. A caller awaits the call and ends it through its context, which kills the group.

## sessionstate

- Nothing.

## timeline

- `null` for a list of choices or commands that is there and empty. `[]` is written, and the app reads both.
- The cancelling of a pull that has begun to read. It answers with what it found. A courier cancels only when it closes.
