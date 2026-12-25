# What the commands leave out of cmd/attnd and internal/client

What `src/commands` and `src/client.rs` do not have of the Go, or do in another way, with what happens in its place. What the daemon leaves out is in the `unconverted.rs` of each feature. `scripts/attnd-compare/run.sh` compares both programs. A case there that expects a difference gives its reason.

## Left out

- The functions of `internal/client` that no command calls. `attn` sends those commands itself. The client has what the commands use: a request with one answer, `doc watch` and `bus`.
- Arguments that are not UTF-8. Each byte that is not becomes U+FFFD.

## In other words

- The words of Go's JSON decoder for a value of the wrong type, for a file, an answer or stdin that attn did not write. The syntax errors that the commands print are Go's.
- The random part of a temporary file's name in an error.
- A regular expression that Go refuses as too large can run, and `\p{Cs}` matches nothing.
- The name of a JSON field in another letter case, and a cursor file of `pr wait-ready` with `null` in place of a value. The field is left at its default, and the cursor starts from the current state. attn writes neither.
- `_probe-tui` with an interval of zero or less ends with 101, Rust's code for a panic, and not with 2.
- `pr wait-ready` keeps every feedback id in the cursor when its output cannot be written. Go sorts them in place and can lose one.

## Differences that are kept

- `instance clean` and `daemon stop --terminals` refuse a data folder that was copied while its terminals ran. Go ends the terminals of the original.
- A failed update leaves the `.previous` copy of a program that is a link on macOS as a link. Go leaves a copy of its target.
- `_run-command` and `_run-script` are started only by attn, which sends one JSON object that ends its line. Other input is not compared.
