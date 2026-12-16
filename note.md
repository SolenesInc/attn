Landing 2 of seed s-zyxmym (browser tabs survive a restart and show in the sidebar). The daemon side landed in b4353b0c2.

- The app reports a browser page's tabs with `desktop_update_tile` `tile_tabs`/`tile_tab_shown`, restores them when the page opens again (after a quit or after a desktop switch freed it), and the macOS host makes a restored tab's web view only when it is first shown.
- The sidebar draws a row per stored tab under the browser tile's row; a press shows that tab, and on a freed page it opens on that tab loading only it.
- Tried: wire tests (41 browser, mutations for restore, report, echo race, title caps, freed press, retry); a parked host run on an isolated instance: three stored tabs survive a quit and relaunch with one WebContent process, pressing an unloaded tab's sidebar row loads it (+1 process) and stores tab_shown, and closing down to one tab clears the stored list. The recorded VM check (C3) runs on the landed commit.
