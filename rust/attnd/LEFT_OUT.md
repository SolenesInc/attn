# What the commands leave out of cmd/attnd and internal/client

What `src/commands` and `src/client.rs` do not have of the Go, or do in another way, with what happens in its place. What the daemon leaves out is in the `unconverted.rs` of each feature. `scripts/attnd-compare/run.sh` compares both programs. A case there that expects a difference gives its reason.

## Until the Rust attnd is released

No build is for the default instance. A build with `ATTND_BUILT_FOR_INSTANCE=<name>`, which `make rust-app` makes for the instance `rust`, takes that instance's data, port, app, ssh connections and keychain entry as its own. A build without the variable has no instance of its own.

Every build refuses the following, and exits as for any other error:

- A data folder, database or socket below `~/.attn` or `~/.attn-*` of the account, also through a link and with another HOME. The one exception is `~/.attn-<name>` in a build for `<name>`. `prompts`, `version`, `instance` and the starts by attn itself open no instance, or check the one that they are given.
- `daemon ensure`, `plugin`, `preflight`, `_bridge` and `_reverse-bridge` without `ATTN_WS_PORT`, except as the build's own instance.
- An update or an install over an attn that is installed in the account's home, `/Applications`, `/usr/local/bin` or `/opt/homebrew/bin`. A build for an instance refuses every update, because the build that an update makes holds the Go `attnd`.
- `instance clean` and `daemon stop --terminals` on a data folder that was copied while its terminals ran. Go ends the terminals of the original.
- For an instance that is not the build's own, `instance clean` without `ATTN_HARNESS_DATA_DIR` and `ATTN_HARNESS_CONTROL_ROOT`, and on a Mac for a named instance without `ATTN_TEST_KEYCHAIN`. The ssh connections and the keychain are outside HOME. On a Mac it also refuses the app in the account's home and in `/Applications`.
- A path that cannot be resolved, such as a loop of links.

No source builds the outpost binaries of such a build later: its fingerprint names the Rust `attnd`. `make rust-app` builds them with the app, for each platform in `RUST_OUTPOSTS`, into that instance's cache.

## Left out

- `malloc_linux.go`. It sets glibc's arenas for the threads of Go's cgo calls.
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

- A failed update leaves the `.previous` copy of a program that is a link on macOS as a link. Go leaves a copy of its target.
- `_run-command` and `_run-script` are started only by attn, which sends one JSON object that ends its line. Other input is not compared.
