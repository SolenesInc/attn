# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. A package that is not named leaves nothing out.

## All packages

- Go's tests that show wiring. The tests here compare values that Go prints: `internal/rustvalues` prints `testdata/values.json`, and `cmd/promptgen/rustvalues` prints `testdata/prompts.json`.
- Go's zero value of a type that may hold nothing. `Option` takes its place, such as `Option<SystemTime>` for a time that a transcript does not give.
- JSON that only Go's reader takes, and no writer of these files produces. A name in another case is read as an unknown name, which only a rate card refuses. A field that is given twice, a whole number written as `-0`, a null in the list of finished observations, and an object with serde's own key `$serde_json::private::RawValue` make the transcript line or the ledger unreadable. A tool call with that key is shown as it is written, its secrets too. The words of a refusal are serde's.
- The bytes of a character that a limit cuts in two. U+FFFD takes their place, as in Go once the text is written as JSON.
- Some words of an error that the system gives. Go names the call and the path of each step of `os.RemoveAll`, `os.CreateTemp` and `os.Rename`, and the text here names the path that attn asked for.

## activity

- The errors that only `errors.Is` reads. `ReadError` is an enum.

## attnskill

- The mutex as Go has it. A thread that may block holds the lock on the plugin skills, because `sync_plugin_skills` takes `&Fs`. No task holds it across an `await`.
- The folders that `replace_retired_attn_skill_with_pointer` kept, when a later folder fails. The error comes alone, and Go's caller reads nothing else then.
- A file name that is not UTF-8. The walk names it with U+FFFD, so the sync reports that the file is missing, where Go removes or copies it.
- The removal of a folder that is empty and that nobody may read. The sync reports it, where Go removes it.
- A path to `skill_file` that starts with a slash, or leaves the skill and comes back. It names no file.
- `pluginSkillLedger` with the ending `.tmp` on its temporary file. The file is replaced whole, as in Go.

## classifier

- `SetLogger` and `DefaultLogger`. The caller logs, also that it read a verdict from structured output.

## hooks

- The last hook of `ForSubagents`, with nothing to say, after a last line that is longer than 10,000 units. There is none.

## prompts

- `Definitions`, the functions that build nodes, `Manifest`, `DefinitionsHash` and `catalogFamilies`. Go writes them to `internal/prompts/catalog.generated.json`, which `make check-prompts` keeps current, and this crate loads that catalog. The texts are the files below `internal/prompts/content` for both. Moving the definitions belongs to the removal of Go.
- The panic of Go's `Builtin` names the same causes in serde's words.

## sessioncost

- `MarshalText` and `UnmarshalText` by name. They are `Display`, `LedgerKey::parse` and serde's traits.
- `Ledger.Add` is `Ledger::record`, because `Usage::add` adds two amounts. `Clone` is Rust's.
- The last digit of a float past 1e13, where two spellings are equally short. Both name the same number.
- The row that wins when a ledger holds one key in the old and the new spelling. It is the last in sorted order, and Go's is the last in the file. attn writes only the new one.
- The three answers of `Price`. They are the enum `Price`.

## transcript

- `FollowBatch.Events` and `FollowBatch.Usage` as lists. They are iterators over the records.
- A timestamp with an hour of one digit, and the year 1 as Go's word for no time. The first is no time here, and the second is one.
- A file that gets shorter while it is read. The read fails, where Go answers with what it read. The next read starts from the cursor again.
- The path in an error that comes after the file was opened.
- A sum of token counts past 64 bits. The usage of that line is refused, where Go's number wraps.
