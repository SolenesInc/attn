# Left out of attn-modules

Nothing calls this crate yet. Each entry says what happens instead.

## modules

- Every function of `internal/modules` is converted. `Types()` returns the Session types that `cmd/cligen` prints from Go into `src/modules/guide/generated.rs`; once the Go goes, that needs a Rust generator.
- `RunFolder` holds no `syscall.ForkLock`. A program started at the moment another process is spawned can fail with "text file busy"; whoever converts program starts decides.

Differences from Go:

- TOML syntax errors are worded by `toml_edit`, and an unterminated table header names the line before the one Go names.
- With several values of a wrong type in `module.toml`, the first in the document is reported; Go picks one at random.
- A date written where a type belongs is quoted as written; Go prints its `time.Time`.
- JSON syntax errors (saved data, `versions.json`, the pull record, program starts) are worded differently.
- A change that `Tree` applies and `attn-tile` sees differently is listed in `native/crates/attn-tile/tests/tree_apply.rs`.

## catalog

- A map with a number, bool, date, null or list as a key inside a schema or example is refused at load, as are NaN and infinity. Go loads most of them and cannot write them as JSON.
- YAML past 128 levels and receipt paths past 128 segments are refused. Go reads to 10,000; the deepest real file has 11.
- The Go source lints (`refusal_text_test.go`, `probe_parity_test.go`) stay in Go. `mention_test.go`, `catalog_test.go` and `search_test.go` are compared with Go's printed answers instead of converted.

Differences from Go:

- Unknown example keys are listed sorted; Go lists them at random.
- `libyaml-safer` against `yaml.v3`: a tag directly followed by a comma (`[!x, a]`) panics; an unquoted `?` inside a flow value loads; `{a: b:}` and some tab-indented comments are refused; some error texts differ.
- A `+24:00` timestamp is read as text.

## surface

- The typed props structs, choice types and `NewProps` of `kinds_generated.go` are not converted: only the generator uses them.
- `Frame` can be read but not written as JSON.
- `cmd/surfacegen` stays in Go, writes the Luau types and `reference.md`, and now the Rust catalog table. The size test on `reference.md` stays in Go.
- There are no surface commands, stream or plain-text command: nothing serves them yet.

Differences from Go:

- With two bad events in `actions`, the first by name is reported; Go picks one at random.
- Changes from resolved media paths are listed by node id; Go lists them at random.
- A syntax error at a non-ASCII character names the character; Go can name one byte.

## guide

- No `attn guide` command calls it yet: `internal/reading` is not converted here.

## plugins

Nothing is left out; the daemon's plugin handlers are not part of the package.

Differences from Go:

- TOML nested or dotted past 80 levels is refused. Syntax errors are worded by `toml_edit`; the first bad value is reported.
- `.attn-source.json`: a bad `installed_at` lacks Go's trailing detail, syntax errors inside a string differ, and time parsing is slightly stricter.
- Archives: GNU PAX sparse entries and signed header checksums are refused, one zero block ends the archive, and a corrupt deflate stream gives no offset.
- A file name that is not UTF-8 fails the install; Go copies it.
- Removing a folder stops at the first error; Go removes what it can.
- A dropped install kills `git` or `bun` and removes the temporary folders; Go cannot cancel `bun install`. Neither has a time limit on them.
- A missing working directory is reported as `fork/exec /usr/bin/env`.
