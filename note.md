The Rust workspace on `main` compiles again.

Two landings had crossed. One made every process that the Rust code starts go through a shared starter, which gives programs the file limit the daemon itself began with. The other, landed just before, added language servers that still built their start command the old way. The language servers and their install commands now use the shared starter too, so they also get the original limit of open files.

The daemon that everyone runs is the Go one, and is not touched.
