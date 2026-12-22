**A module's screen can open files by type.** A screen in `module.toml` says `opens = ["csv"]`. A CSV then opens in that screen from `attn open`, from a link in a document, ask or terminal, and from a module's new `file.open` command. Settings, Files and locations, has a "File openers" row for each such type, where you choose another opener or go back to the default.

This is behind the experimental setting `tile_calls_enabled`, which is off by default. While nothing is declared or chosen, every file opens as before, with the setting on or off.

One list, `internal/filetypes`, now decides which files a link opens. It replaces three. A link in a document still starts no program and opens no symbolic link to such a file.

![A terminal link opened a CSV in a module's Chart screen](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e460b38b21928d12d73fc3f342a66cb88912527c7fe9d7c4abe5efc401f55d5f.png)

![The same CSV in the Editor, after choosing it as the opener](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ab9473b57f79a8396a01cd12e9e63aed9eafeed4f7cbb9c0e8faa27f9c523a03.png)
