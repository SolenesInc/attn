# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. A package that is not named leaves nothing out.

## All packages

- Go's tests that show wiring. The tests here compare values that Go prints (`internal/rustvalues`) and the corpora that both languages read: `cli/testdata/instance.jsonl` and `internal/machinename/testdata/names.json`.
- Go's zero value of a type that may hold nothing. `Option` takes its place, such as `Option<Party>` for an empty `who.Party`.
- The words of Go's JSON reader after `not a JSON object like …:` and the like. The words are serde's, and they appear only when a person or a file gives text that is not the JSON asked for.
- Bytes that are not UTF-8 in an environment variable, a path or a link's target. They become the replacement character, where Go keeps them. Every path that attn makes is UTF-8.

## automode

- `NewEnvironment`. `Environment::default()` is the same.

## buildinfo

- `Patch`, `Override` and `DefaultOverride`. Only Go's test world patches a build, and it patches this one through the same slot.
- The commit and the changed flag that Go's compiler stamps into a binary. A build says what `ATTN_VERSION`, `ATTN_GIT_COMMIT`, `ATTN_SOURCE_FINGERPRINT` and the like held when it was compiled. No release builds this crate yet; one that does has to set them, where the Makefile passes `-ldflags` to Go. A build without them says `unknown` and not dirty.
- The variables themselves. `get()` returns them together, because nothing changes them after the start.

## colors

- A number where a color belongs is refused with the number as it was written, such as `1.0`. Go writes `1`.
- Writing a scheme as JSON. `Scheme` is only read here; a protocol message has a type of its own for it.

## command

- `any` as a result. A handler returns `Then`, whose answer is JSON already. `Teaching` is `Then::teach`, which marks it.
- Arguments that only Go's JSON reader takes: a name in another case, a repeated name, or a null inside a list of texts. They are refused. The words after `arguments:` are serde's.

## config

- `ReloadForTesting` and `ScopeTestEnvironment`. The environment is read at each call, and a test runs the code in a process of its own.
- The panic under `go test` when `ATTN_DATA_DIR` is unset. A binary that cargo built for a test panics in its place.

## crashpoint

- Certain death. A caller that drops `at` while the point is paused goes on, where Go's goroutine cannot be cancelled. `at_blocking` cannot be dropped.

## delegationprefs

- `Defaults`. `DelegationPreferences::default()` is the same.
- The error types. Each is its text; `CONFLICT` is the text that Go's `ErrConflict` has.
- A kind that did not change is no change. Go compares the pointers of two kinds, so it writes a line for each choice that has one, such as `a/two: codex default model → codex default model`, whenever any part of the settings is saved. This is a defect in Go.

## embedfiles

- The error of closing the new file. Rust's `File` does not report one. A write that a local disk refuses fails at the write.

## keychain

- go-keyring. `src/keychain` reads and writes the entries that it does: security(1) on a Mac, and the Secret Service on Linux. Its Windows and fallback parts are left out; Go's daemon runs on neither.
- A secret that is not UTF-8. Attn's secrets are text, and other bytes would come back as the replacement character. The value is always stored with the content type of text.
- A connection that a caller waits on. Each call runs on a thread of its own, to its end, as a goroutine does. A caller that gives up on a `set`, as `setMovedSecretInKeychain` in `internal/store` does after 5 s, must not drop the call: it starts the call in a task of its own, which deletes what arrived too late.

## launchcontract

- `ResolveApprovalRoute` is `ApprovalRoute::resolve`.
- A stored route as the enum. Go reads an empty or unknown route from an old record, so a record holds text, and `ApprovalRoute::read` turns it into a route or `None`.
- `null` for the arguments or environment of a launch that has none. `[]` is written, and both are read.

## logging

- `Infof`, `Errorf` and `Debugf`. `format!` makes the text.
- The mutex that Go holds while it writes the file. A thread of the logger's own writes it, in the order of the calls. `flush` waits for what was logged before it. A stop and a failed start have to await it, and a panic writes its own file (`attn_rt::panics`), because lines that still wait end with the process.
- `Close`. The file closes when the logger is dropped.
- `DefaultLogPath` is `config::log_path`.
- The limits as arguments. Go's tests set small ones; the test here grows a file past the real one.

## pathutil

- The error of `EnsureGUIPath`. Go returns one only when `PATH` cannot be set, which a `PATH` made of folders that exist does not cause.

## protocol

- Generated wire types, enums and the limits that the CLI needs too. They are in `attn_protocol`, with `BodyLen` and `Alphabet` of `shortid`.
- `placement_generated.go` (`SocketPlacement`, `CommandRuns`, `Locator`). It is generated, and only the daemon's routing reads it. The crate that converts routing generates it.
- The `Cmd…` and `Event…` names. A message type names its command in `Command::CMD`, and an event type fills in its own name.
- `ParseMessage`. `attn_rt::receive` reads a frame's command and hands the frame to that command's handler. A `delegate` handler takes `protocol::Delegate`, which refuses the retired fields. The refusals are Go's, but for the words after `unmarshal <command>:`, which are serde's. A frame that repeats a field, or is a JSON list, is read differently from Go; no client writes one.
- A field whose name differs from the wire's only in case. Go's JSON reader takes it, and serde does not. The clients write generated names.
- `Timestamp` and `TimestampNow`. The wire types hold text; `timestamp_time` and `timestamp` convert it.
- `TrimID`, `Ptr`, `Deref`, `DerefOr` and the `…ToValues` functions. `str::trim` and `Option` do this in Rust.
- Any error with a `Refusal()` method as a refusal. `refusal_of` finds a `RefusedError` in the chain, so an error that refuses wraps one, and `because` keeps its cause.

## setting

- The error type of `Refusal`. It returns the text, and the caller makes the error it needs.

## textdiff

- `Changed`. It is in `attn-livedoc`, whose document code is its only caller.

## unixsock

- The tokio listener. The one returned is the standard library's and does not block; the caller hands it to tokio.

## who

- `Scan`, `Value`, `MarshalText` and `UnmarshalText` by name. They are implementations of rusqlite's and serde's traits. `or_nobody` reads a column or field that may be empty.
- `ErrNobody` for an empty value. `None` cannot be a `Party`, so a field that must name somebody has the type `Party` and the compiler refuses `None`. A field of type `Option<Party>` writes null.
