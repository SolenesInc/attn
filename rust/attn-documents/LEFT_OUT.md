# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. A package that is not named leaves nothing out.

## All packages

- Go's tests that show wiring. The tests here compare the answers that Go prints: `internal/rustvalues`, `internal/attndoc/testdata/edit-vectors.json` and `internal/livedoc/testdata`.
- Mutexes and contexts. A function that takes `&Fs` runs on a thread that may block, so the caller chooses it: `attn_rt::files::run` for attn's own folders and `attn_rt::files::outside` for a path that a client names. What has started runs to its end when the caller leaves.
- The words of Go's JSON and YAML readers. The words here are serde's and libyaml's.
- A JSON field in another letter case, which Go reads. No client writes one.
- The machine's own offset in a time that Go writes, such as `+01:00`. Times are written in UTC, and both are read.
- A file or folder whose name is not UTF-8. A note with such a name, and all that is in such a folder, is neither listed nor watched. Go lists it under a name that no client can open. A note's content keeps such bytes.
- Error values to compare with. Where a caller tells errors apart, the error is an enum; elsewhere it is its text.

## attndoc

- `markdown.go`, `doc.go`, `codec.go`, `ops.go` and `gfm_parser.go` are in `attn-markdown`, which the app uses too. What that crate leaves out is in its `lib.rs`.
- The names of block types, marks and operations as constants. They are the text itself.
- `CloneDoc` and `CloneBlock`. `clone` copies the whole.
- `IsAttnDocPath` is `is_attndoc_path`.
- The escape that Go writes for half a character. An edit that cuts a character in two saves the replacement character itself.
- The error of an operation of an unknown kind after others in one list. Reading the list refuses it, so no earlier operation's error is named instead.

## livedoc

- `diff.go` and `splice.go` are in `attn-livedoc`, which the app uses too.
- Text that is not UTF-8. A `Document` holds only text, where Go keeps the bytes of a file that a person opens. Whoever opens such a file has to refuse it, or it would be written back changed. A stored document whose marks cut a character, which Go leaves after such a file, is read without those marks.
- An offset or a length below zero. Reading the operation refuses it, where Go refuses it when it applies the operation.

## document

- The kinds of a question and of its condition as types. The protocol has them as text.

## notebook

- fsnotify. `watcher/linux.rs` reads inotify and `watcher/mac.rs` reads FSEvents and kqueue, as Go does on each.
- The loss of a folder that is renamed inside the tree. When Go hears of the new name before the old folder's own event, it drops the new watch and tells of nothing more below it. This is a defect in Go. The watch here stays, also when a folder moves into one that was made just before.
- Values of the front matter inside a list or an object, and what an alias stands for inside them. Only the text at the top level is read, as every caller does. A value that is not text is `None`.
- A few forms of YAML that yaml.v3 reads against the standard. In 652,503 made-up texts 17 are read differently: a second document whose first line Go does not reach, a comment after `? `, a key over two lines in `{}`, `!!binary` that is not UTF-8, a tag that holds a flow character or has a comma behind it, such as `!x[y` or `[!x, a]`, and some text after a mapping in `{}`. Such a note is read as one without front matter.
- The folder of a `Watcher` whose daemon has begun to stop. `new` refuses it.

## files

- `Files` as a struct of functions. The daemon gives it a `Machines`.
- The scope of `Tickets` as a context. A `Scope` belongs to the connection and ends its tickets when it is dropped, or when its context ends.
- An owner who gets a kept copy while the cache makes room. `Cache` asks which owners last before it takes its lock, and counts one who came later as lasting.
- A file's size below zero, which only a broken machine could send. Reading it refuses it.
- The error of removing a staged copy after a failure. The failure is reported, and `recover` removes what is left.
