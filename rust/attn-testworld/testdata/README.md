# Data of older releases

`synced-by-v0.18.0.tar.gz` and `synced-by-v0.20.0.tar.gz` each hold the data folders of a home and of its outpost, as that
release left them: a Notebook that both machines had in sync through the Go engine, and the engine's index on each. They
come from a stack test that ran in a checkout of the release's tag. The programs, sockets, logs and backups are left out,
and the folders that attn noted down are named `/made-by/home` and `/made-by/outpost`. `tests/wire/updated_sync.rs` starts
this attn on them.
