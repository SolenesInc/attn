# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place.

## All packages

- Go's tests one by one. `internal/rustvalues` prints Go's answers to `testdata/values.json`, and the tests here start real processes and talk to the `attn-pty-host` of this checkout.
- The words of Go's JSON reader and of its network errors past the first cause. The words are serde's, or `i/o timeout` and `EOF`.
- `null` in place of a text or a number, and a field whose name differs only in case. They are refused, or read as missing. The hosts and Go write neither.
- `null` for a list that has nothing. `[]` is written, and both are read.
- Glob characters in a folder's name. The name is taken as it is.
- A message without the end of its line. A host ends each one.
- A wait without end for `ps` or a host to start. `ps` has a minute, and a host 45 s to start and then 45 s to be ready.
- Which entry of an artifact's folder could not be removed. The error names the folder.
- Process ids past 31 bits. A record with one is unreadable.

## harnesshost

- A watch that was taken while the last other one closed, and so lost its connection at once. It opens a connection of its own.
- The exit of a host after the daemon began to stop. The runtime collects it for as long as it lives, and nobody is told.

## ptyhost

- `.tmp` at the end of a staged artifact's name. Only the import that made the file reads the name.
