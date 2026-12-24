# Left out of attn-modules

Nothing calls this crate yet. Each entry says what happens instead.

## modules

- Every function of `internal/modules` is converted. `Types()` returns the Session types that `cmd/cligen` prints from Go into `src/modules/guide/generated.rs`; once the Go goes, that needs a Rust generator.
- `RunFolder` holds no `syscall.ForkLock`. A program started at the moment another process is spawned can fail with "text file busy"; `attn_rt::process` offers no such lock; whoever converts program starts decides.

Differences from Go:

- TOML syntax errors are worded by `toml_edit`. An unterminated table header names the line before the one Go names, and of several syntax errors a later one can be reported.
- A table that is defined twice in a way TOML forbids is refused, such as `data.cards.saved = true` followed by `[data.cards]`, or a table added to an inline one. Go reads it, so a module that has one stops running until its `module.toml` is corrected.
- TOML nested or dotted past 80 levels is refused.
- With several values of a wrong type in `module.toml`, the first in the document is reported; Go picks one at random.
- A date written where a type belongs is quoted as written; Go prints its `time.Time`.
- JSON syntax errors (saved data, `versions.json`, the pull record, program starts) are worded differently. In the last three, Go also accepts a key written twice or in another case, and null for a text; attn never writes those.
- A file or folder name that is not UTF-8 is refused, because the store's paths are text. Go keeps the file under a changed name.
- When a check passed and writing `versions.json` then failed, `Taken.ran` is false. Go says true, though the version did not start to run.
- Removing a folder stops at the first error and names the folder; Go removes what it can.
- An error on closing a replaced file is not reported, and a failed write of a module file is worded as a failed open.
- A change that `Tree` applies and `attn-tile` sees differently is listed in `native/crates/attn-tile/tests/tree_apply.rs`.

## catalog

- A map with a number, bool, date, null or list as a key inside a schema or example is refused at load, as are NaN and infinity. Go loads most of them and cannot write them as JSON.
- YAML past 128 levels and receipt paths past 128 segments are refused. Go reads to 10,000; the deepest real file has 11.
- The Go source lints (`refusal_text_test.go`, `probe_parity_test.go`) stay in Go. `mention_test.go`, `catalog_test.go` and `search_test.go` are compared with Go's printed answers instead of converted.

Differences from Go:

- Unknown example keys are listed sorted; Go lists them at random.
- `yaml.v3` takes `,`, `[` and `]` written straight after a tag as part of the tag and loads `[!x, a]`; `libyaml-safer` 0.3.0 does not, and panics on the comma inside a flow collection. Each is refused.
- `libyaml-safer` against `yaml.v3` in `attn_rt::yaml`, otherwise: an unquoted `?` inside a flow value loads; `{a: b:}` and some tab-indented comments are refused; some error texts differ. Of 60,019 mutated automation definitions, which the same reader reads, 58 are refused in other words or for another of their faults first, and none is accepted by one side alone.
- A timestamp whose offset is 24 hours or more (`+24:00`) is read as text; Go reads a time it cannot write as JSON.
- `!!null` written on a mapping where Go has a pointer (a group's `map` or `reference`) loads; yaml.v3 refuses it. Only the built-in YAML is read, and nothing writes that.

## surface

- The typed props structs, choice types and `NewProps` of `kinds_generated.go` are not converted: only the generator uses them.
- `Frame` can be read but not written as JSON.
- `cmd/surfacegen` stays in Go, writes the Luau types and `reference.md`, and now the Rust catalog table. The size test on `reference.md` stays in Go.
- There are no surface commands, stream or plain-text command: nothing serves them yet.

Differences from Go:

- With two bad events in `actions`, the first by name is reported; Go picks one at random.
- Changes from resolved media paths are listed by node id; Go lists them at random.
- A syntax error at a non-ASCII character names the character; Go can name one byte.
- A node that gives `c` three or more times: Go fills a longer list with the children that a shorter one left behind, Rust reads those children fresh. No program writes a key three times, and matching it means keeping dead nodes in `In`.

## guide

- No `attn guide` command calls it yet: `internal/reading` is not converted here.

## plugins

Nothing is left out; the daemon's plugin handlers are not part of the package.

Differences from Go:

- TOML nested or dotted past 80 levels is refused. Syntax errors are worded by `toml_edit`; the first bad value is reported.
- `.attn-source.json`: a bad `installed_at` lacks Go's trailing detail, syntax errors inside a string differ, and time parsing is slightly stricter.
- With two bad HTTP headers on an MCP server, the first by name is reported; Go picks one at random.
- Archives: GNU PAX sparse entries are refused, one zero block ends the archive, and a corrupt deflate stream gives no offset.
- Archives: a long name or PAX record past Go's 1 MiB limit is read whole into memory, because `tar` takes no limit. Only an archive made to do it has one, and installing a plugin already runs what it brings.
- A file or plugin folder name that is not UTF-8 is refused; Go takes it.
- Removing a folder stops at the first error; Go removes what it can.
- A dropped install kills `git` or `bun` and removes the temporary folders, and a swap that its caller never got is rolled back. Go cannot cancel `bun install`. Neither has a time limit on them.
- A missing working directory is reported as `fork/exec /usr/bin/env`.
- With no environment given, `git` and `bun` see the caller's `PWD`; Go sets it to the folder they run in.
