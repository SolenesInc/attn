An agent can now change attn's sidebar while attn runs, behind `modules_enabled` (off by default). `attn module guide` (the tool `module_guide`) teaches screens, places, module data, module commands, and apply and undo. `attn module guide types` gives the Luau types of a session, desktop, seed and bed. The app now feeds screens `attn.seeds` and `attn.beds`.

A kept list can draw a head for each section as rows of the same scroll (`head`, `list:sections()`). A new version of a screen keeps each list's cursor and scroll. Undo of a built-in module's first version now runs the built-in again and keeps the folder's edits.

Proof: a fresh agent told only "group my sessions by seed bed and make the waiting rows stand out" read the guide and applied a regrouped sidebar in 46 s. The clip replays that agent's exact version on a second instance with the same data copy:

![replay](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1a333509693a140a1c57cd78b52df083292016070d04f23c203d91603ab849ee.mp4)
