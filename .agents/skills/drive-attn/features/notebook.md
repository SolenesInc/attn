# Notebook

The Notebook is your folder of plain markdown files: a daily journal with one file a day, and notes on what you know. You read and write the Notebook in attn, either over the whole window or in an editor tile beside your agents, and every agent can read and write the Notebook too. The same editor opens any markdown file, including files in a repository or on an outpost, and lets you invite agents into a file to edit and discuss it together.

- **People:**
  - `notebook.openFullscreen`, the book button in the title bar (`titlebar.notebook`), and the palette's "Open the notebook" open the Notebook over the whole window.
  - "Open the Notebook" in the launcher's list of notes, the palette's "Open Editor tile", and `notebook.openTile`, which has no key by default, open an editor tile beside the agents. The tile opens on the folder of the agent on screen, or on the Notebook when no agent is on screen.
  - `note.open` and the palette's "Open a note" list the recently used notes in the launcher and highlight the one used last. Note in the launcher, the palette's "New note", and `note.new`, which has no key by default, open the same list on "New note". Typing searches every note. A note opens beside the agent.
  - Inside the Notebook or an editor tile, `file.open` finds a note by name, and in the Notebook, while the Board is on ([modules.md](modules.md)), a board too. Everywhere else, `file.open` opens the finder for all files ([markdown.md](markdown.md)).
  - `notebook.toggleFiles` shows the files pane with the files, the headings of the current note, and the notes that link to it. While the Board is on, the Notebook's pane, but not another folder's, starts with the boards, where the user makes, opens, renames and deletes them.
  - "+ Collab" on a note or a markdown tile invites agents into the file. A rail beside the text then holds the agents' suggestions, their threads, and the user's replies.
  - The status line counts the agents' edits that the user has not reviewed. `notebook.nextReview` moves to each edit and each suggestion in turn.
  - Selecting text offers Refine, which asks a model for rewrites. The other actions on a selection are in [annotations.md](annotations.md).
  - **Settings → Files and locations** holds the Notebook folder and the policy for agents' edits.
- **Agents:**
  - Agents read and write Notebook files with their own tools. `attn settings get notebook.root.effective` prints the Notebook folder, and `attn skill --reference notebook` prints how the Notebook is organized.
  - `attn journal append` writes to the journal.
  - `attn doc` reads any markdown file or attn doc. `attn doc` also edits and discusses a file that the user invited the agent to.
- **Triggers:** outposts keep a copy of the Notebook in sync on their own ([outposts.md](outposts.md)).

## Differs

- **Collab:** without Collab, the file on disk is the only copy, so a change on disk while the editor holds an unsaved edit creates a conflict that the user settles. In Collab, the daemon merges what the user types with what agents write, and marks each agent's edit until the user reviews it.
- **Who wrote a passage:** under "Suggest on yours", text counts as the user's unless attn knows that an agent or another program wrote it. Everything that was in the file before Collab started counts as the user's too.
- **Narrow windows and tiles:** where the editor tile or the fullscreen Notebook is under 860 points wide, the Collab rail stays hidden behind a Rail button. When there is room, the rail always shows during Collab.
- **Links:** in the Notebook and in an editor tile, pressing a link places the caret inside the link, and holding the modifier while pressing follows the link. In a markdown tile, a plain press follows the link, or copies an agent's or a seed's ID ([desktops.md](desktops.md)).
- **Attn docs:** with `attn_docs_enabled` on, new notes and converted notes are `.attndoc` files made of blocks. Agents edit `.attndoc` files without an invitation, and `.attndoc` files have no Collab.
- **Refine:** Refine needs a model for background calls set in `model_calls.agent`, and headless tasks turned on ([model-calls.md](model-calls.md)).
- **Durability:** notes are plain files on disk and do not need attn. An editor saves within a second of the last key. The editor also saves when its tile closes, when another note opens, and when the profile changes, writing to the profile where the text was typed. If a save fails while the editor is out of sight, attn shows a notice.
- **Profiles:** each profile has a Notebook folder setting. Leaving the setting empty uses the default folder, which profiles with an empty setting then share. attn refuses any folder that lies inside or contains another profile's Notebook, and changing the folder moves no files.
- **Outposts:** an agent on an outpost works in that machine's copy of the Notebook, while `attn journal append` still writes at home. If an outpost's folder already holds files when its first sync starts, attn renames that folder with `.before-sync-` and the date in its name.
- **Dates:** a journal entry goes to the day of the home's clock, not the outpost's clock.
- **Accessibility:** the editor is a text area named "Note", whose value is the markdown, not the drawn page.

## Traps

- A new instance has no Notebook folder until something writes to the Notebook. `attn journal append` creates the folder.
- Prove an edit by checking the file on disk, not what appears on screen.
- A failed save does not retry on its own. Pressing the next key or leaving the note tries saving again.
- A note with an unsettled conflict stays open: opening another note does nothing until the user overwrites or reloads the conflicting note.
- A new editor tile opens with its finder in front. Close the finder before pressing anything in the tile.
- The Collab menu can open with an agent already selected, such as the agent invited last. Check the selection marks before pressing a name, because pressing an already selected name removes that agent.
- The daemon knows that an agent wrote to a file only from the agent's harness hook. Because the mock harness runs no hooks, call `attn _hook-tool-use` after the write, as a real harness would. Without that hook call, the edit counts as made outside attn.
- The launcher finds a note only when its file name holds every typed word, while the Notebook's own finder also matches folders and scattered letters.
- When creating a note, the launcher offers only folders that already hold a note, and remembers the folder picked last.
- When a table cell changes, attn pads the table's columns, so compare words rather than whole lines.
- The buttons beside a block of an attn doc show only while the pointer is on the block.
- After pressing "Overwrite anyway", nothing has keyboard focus. Press inside the note before typing again.
- **Known fault:** an opened `<details>` block stays open in the next note too if that note has a `<details>` block on the same line. Close the block again after opening it.
- The palette and the screen say "Editor tile", while attn's own state calls the tile `notebook`.

## By hand

- **Rewrites by a real model:** with headless tasks on and a harness signed in, refine a paragraph and pick Diagram. The card draws the diagram, and `attn model log --task editor-refine` lists the call.
- **Who wrote what:** in a note with an agent's edits, hold Alt. Each author's text takes that author's color until you let go.
- **Choosing a folder:** "Browse…" in an editor tile's list of roots opens the system's own dialog. Pick a folder, and the tile lists its files. Cancel, and the tile keeps its root.
- **Two edits of one tile:** because `bridge` drives only the main window, type in the popped-out tile's window using the platform's input tools ([desktops.md](desktops.md)).
  - Make the note's folder read-only and type a first line in an editor tile. Pop the tile out, press in the note, type a second line in the popped-out window, and bring the tile back. The tile shows the first line.
  - Make the folder writable, then pop the tile out and bring it back. The file on disk holds the first line, and the tile shows the second line.
  - Type one more letter. The tile reports the conflict, and "Overwrite anyway" saves the second line.
