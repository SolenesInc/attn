Split attn's single mixed `attn.db` into three purpose-built SQLite databases: authoritative `home.db`, local `machine.db` (machine identity, local machine settings, worktrees, saved checkouts, adapter terminals, supervised parks), and ephemeral `mirror.db` (outpost home cache).

Existing single-file `attn.db` installations migrate losslessly on startup with a pre-migration backup, and Home Move now transfers `home.db` intact without table splicing, `machineTables` allowlists, or `copied_from` hybrid triggers while leaving `machine.db` untouched on both sides.
