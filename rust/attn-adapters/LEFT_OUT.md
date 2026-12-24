# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place, and each answer that differs from Go's.

## Everywhere

- JSON and TOML that cannot be read are worded by `serde_json` and `toml_edit`, and failed connections by `tokio`, `hyper` and `tungstenite`. A field name of JSON in another case is an unknown one, and TOML keys still match in any case.
- A folder of one call is removed right after the call returns, by `attn_harness::Scratch`. Go removes it before. Claude's spare and its model discovery wait for the removal.

## builtinfacts, chatdef, marks

- Nothing.

## plugin

- Nothing is left out.
- A model whose effort levels the plugin left out has `[]`. The Go daemon makes the same of its nil list later.
- The metadata of a launch passes through `serde_json::Value`, so a number past 64 bits loses digits.

## claude

- `oneshot_realclaude_test.go`, which asks the real program, stays in Go.
- A Claude config that is `null`, or whose `projects` is, gets the folder's trust. Go panics.
- A Claude config with bytes that are not UTF-8 is refused and stays as it is. Go writes it with those bytes replaced.
- A cost bound in Go's hexadecimal or underscored notation is refused.
- A negative API duration counts as none.
- Dropping a spare, or the answer it is working on, ends its program and then removes its folder. A spare that fails to start says so once its program has ended. Go removes the folder of one that fails to start without that wait.
- A second question to a spare that is still answering is refused at once. Go refuses it after the first one's answer.
- `Cli::discover` gives the reason that a CLI cannot be used in `Found::err`. Go returns it beside the `Found` too.

## codex

- `HeadlessArgs`, a second name of `codexToolFreeHeadlessArgs` that only the Go test which prints the expected values calls.
- A Codex config with `projects = { … }` on one line is refused and stays as it is. Go adds a table that makes the file unreadable to Codex.
- A client that asks for the shared server's socket in a broken handshake gets 400. Go answers some with 426 or 405.
- The parameters of a request that attn does not change reach the server as they were sent. Go writes their numbers anew.
- While the daemon stops, a start of the app-server is refused before attn greets the server. Go greets it first.

## opencode

- JSON with a key twice, or with `null` among the `resources` of an ask, is refused. Go takes the last one, and an empty text.
- A model with no levels of effort has `[]`. Go writes `null`.
- An answer such as `007` to a schema of a bare number gives 7. Go gives 0.
- Each request makes its own HTTP connection.
- Views and conversations are visited in the order of their names. Go's order is random.

## server

- The errors that a killed program leaves open are read for 5 more seconds. Go reads until they close, and holds the profile's start.
- A lease ends when it is dropped, and what follows it runs in the background.
