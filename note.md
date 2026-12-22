Test worlds no longer leave socket and fake-SSH directories in `/tmp`.

Plugin stack tests sometimes waited a minute for `harness_catalog` and failed. The plugin's bun process had not started: bun reads every folder above the script it runs, and `/tmp` on the shared Linux machine held about 90,000 entries, mostly socket directories that earlier test daemons left. Nothing about a real install changes at start, because it reuses one directory per data dir.

`attn instance clean` now also removes the instance's OpenCode socket directory, which it used to leave behind.

Directories already in `/tmp` stay until someone clears them.
