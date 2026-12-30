You can now reload a local folder module or update a Git-installed module straight from the command palette in the desktop app.

Since attn no longer watches local module folders on disk, editing a folder module or pulling a new Git commit previously meant switching to a terminal. Now the palette lists **Reload `<title>`** for every module installed from a folder (showing its machine path, with local home paths shortened to `~`) and **Update `<title>`** for every module installed from Git (showing its URL and optional ref). When the active tile shows that module, the command sorts to the top of the palette. Built-in modules, plugin modules running at version 0, and modules with no recorded source offer neither.

![Reload Demo pinned at the top of the command palette](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7911bf3a92754d0fd29db7e08ddb4542cd63a359fb0f676ce653d70bcc7c8bc3.png)

![Demo tile updated to v2 with the Reloaded Demo notice](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5d433917001c1d15fd125d7ccd4f04abee2a5ebaa502c11ea9d467609695312c.png)

![Update Upkeep pinned at the top of the command palette](https://land-feed.caketroll.cloud/m/SolenesInc/attn/638b65b24e5d68a7aefec37da5f49e4d7a817db464750a6364e0780177d3a845.png)

![Upkeep tile updated to v2 with the Updated Upkeep notice](https://land-feed.caketroll.cloud/m/SolenesInc/attn/584b66b00797278069a0a0919cb0206a53508024c493d78f6b582fa03fdbb238.png)

Picking the command sends a `module_refresh` request to the home daemon, which shares the same `reload_module` and `update_module` path as the CLI under the client's selected profile. The daemon replies with whether another version now runs (`changed`), the running version number, or a CLI-formatted refusal, and the app displays the outcome in a profile-scoped notice (`Reloaded`/`Updated <title> (version <v>)`, `<title> is already up to date`, or `Could not reload`/`update <title>: <error>`).

```mermaid
sequenceDiagram
    participant App as Native App
    participant Home as Home Daemon
    participant Source as Folder or Git Remote
    App->>Home: module_refresh (module, reload | update)
    Home->>Source: read folder snapshot or shallow clone
    Source-->>Home: files
    Home->>Home: validate & commit version (shared with CLI)
    Home-->>App: module_source (if changed) + module_refresh_result
    App->>App: redraw tile & show outcome notice
```

Installing, creating, forking, undoing, restoring, and removing modules stay on the CLI and agent tools (`D10` of `s-9tnsqg`).
