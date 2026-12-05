Notebook notes are now live documents. While an agent writes the note you have open, with its file tool, you keep typing: both changes land in the editor and the file, no "changed on disk" notice appears, and ⌘Z takes back only your own typing. Each editor sends its edits to the daemon as they are typed. A dropped connection resumes and sends only what the daemon lacks. The daemon now gives every open its own client id, so the fullscreen Notebook and an editor tile on the same note type and close independently.

Only `.md` notes in the Notebook are live. Editor tiles rooted at other folders, and other files, still save themselves with conflict notices, as before.

![An agent's line and the user's typing in one note](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c67da272cc4a5fe45c95d8ea4c9872581fc897443984386389dc5b5b8fff5514.png)

[Recording: the agent writes while the user types, then undo](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7e75af594e5f7ce9c8ebe02fa1626be8feafe838612bfc49fa2e56ac2351a36b.mp4)
