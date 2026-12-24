The Linux checks on main pass their file-ownership test again.

The Go port of the Claude SDK keeps a list, `families.txt`, that puts each of its files in one feature family, so that two families never edit the same file. A test fails when a file is missing from the list. The change that moved the SDK's transcript functions to Rust added `transcript_rust.go`, which runs transcript test cases against the Rust code, but did not list it. It is now listed under `sessions`, the family of `transcript.go`, which runs the same cases against the Go code.

Nothing in the product changes.
