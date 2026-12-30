# Annotations

Annotations let you answer an agent the way you mark up a draft. You mark a passage of an agent's reply in its terminal, or of a document in a tile, and give each mark a label, a comment, or a request to delete the passage. You then send all the marks to an agent as one message that quotes each passage alongside what you said about it.

- **People:**
  - **In an agent's terminal:** an Alt-drag across the agent's words marks the selection and opens a popup with three labels, "More labels", "Write a comment", and "Remove this annotation". An Alt-click on a mark reopens that popup. The "Annotations" panel at the bottom right of the terminal lists the marks, includes a field for a note that goes with them, and has "Send all". `terminal.sendAnnotations` also sends the marks.
  - **In a markdown file:** selecting text in a markdown tile, a folder's editor tile, or the fullscreen Notebook opens a toolbar with Delete, Comment, and the labels. The toolbar also has Refine, which belongs to [notebook.md](notebook.md).
  - **In a seed tile or a review document:** selecting text opens a similar annotation toolbar. While the toolbar is open, typing starts a comment, and Alt with a digit picks one of the labels behind "Quick label".
  - **On a diagram:** a drawn Mermaid diagram takes a comment as a whole. "Comment on diagram" appears when the pointer is over the drawing.
  - **In the header of a document's tile:** use "Overall note" to write a note on the whole document. "Notes" opens the review notes, which list all the marks. The send button names the session that gets the marks, and the menu beside the send button lets you pick another session.
  - **In the status line of the Notebook and of a folder's editor tile:** the same count, send button, and choice of agent appear at the bottom ([notebook.md](notebook.md)).
  - **Shortcuts and the palette:** `markdown.sendAnnotations` sends the marks for the document that has keyboard focus. `notebook.comment` and the palette command "Add comment on selection" open the comment box. `notebook.chooseAgent` and the palette command "Choose the note's agent" pick the agent in the Notebook and in a folder's editor tile.
- **Agents:** an agent has no command for annotations. Instead, the agent receives annotations as a message from the user. That message starts with "Feedback on your last message." for a terminal and with "# Markdown Annotations" for a document. Four labels add an instruction for the agent, such as "Show the receipt", which asks what backs a claim.

## Differs

- **Where the marks go:**
  - Marks from a terminal go to the agent in that terminal.
  - Marks from a file go to the session that opened the file until you pick another live session in the profile. The menu lists the sessions on the current desktop first.
  - Marks from a seed go to the session that tends the seed, and the menu beside the send button offers "Note on seed" instead of other sessions. When no session tends the seed, the marks go to the seed's log ([garden.md](garden.md)).
  - On a review document, the send button reads "Review" and opens the send sheet, where you add a verdict ([markdown.md](markdown.md)).
- **Restart:** marks wait in a draft until you send them, across restarts of the app or the daemon and through the agent's next turns. Each session has one draft, and each document has one draft, so every tile showing the same file or seed shows the same marks. For a terminal, the app also writes each change to its own disk first so that a crash or a lost connection loses nothing. For a document, the app does not.
- **While a send is under way:** a send removes only the marks that were sent. Any mark that you add or change while the send runs stays, and the panel or the header shows how many marks remain. When a send fails, all the marks stay and the reason shows.
- **Harnesses:** when Codex waits on an approval, attn refuses to send annotations because the Enter key that sends the message would answer the approval instead. Answer the approval and send again. When a permission prompt blocks Claude Code during a turn, attn hands the marks to Claude Code's mod at once, and the agent reads them after the turn.
- **Settings:** while `attn_docs_enabled` is on, a seed's body uses a block editor and has no selection toolbar. Use its Annotate button to comment on the selected words, or on the whole block that holds the cursor when no words are selected.
- **Outposts:** while an agent's host is offline, you can still mark words in that agent's terminal. The "Annotations" panel then says "<host> is unreachable" in place of "Send all".
- **Profiles:** marks go only to a session in the profile that the app shows.
- **Keyboard:**
  - Only the terminal or document that has keyboard focus responds to a send shortcut.
  - In a comment box, `mod+Enter` on macOS and `ctrl+Enter` on Linux save the comment. In the terminal's note field, those same keys send the marks. In a markdown file's comment box, Enter alone also saves the comment, and Shift+Enter starts a new line.
  - Escape closes the label list or the review notes first, then closes the popup or the comment box. In a terminal, Escape discards a change to a comment.
  - A diagram accepts `notebook.comment` once the arrow keys move the cursor onto the drawing in a markdown file, or after a press on the drawing in a seed. In a markdown file, pressing the drawing opens its source instead.
  - While you write a comment in a terminal, you can move the popup by dragging the handle above it or by using the arrow keys on that handle.

## Traps

- A mark with neither a label nor a comment disappears when its popup closes. A press in any terminal closes the popup unless you are writing a comment, whereas a press on the sidebar or in a document does not. Give each mark a label before you make the next mark.
- An Alt-drag over anything other than the agent's own words marks nothing and shows a notice for five seconds. In a shell, that notice reads "live transcript watching is unavailable for this session".
- **Known fault:** when an agent gives the same reply twice in a session, only the first copy on screen can be marked. An Alt-drag over a later copy shows "Only what the agent wrote can be annotated", although the agent wrote it. The replies in a mock agent's fixture never change, so ask for each reply once in a session, or start another session.
- The app reads the agent's messages from the daemon a moment after they appear. Before you mark a reply, wait until `annotations.messages` in `bridge state '{"of":"terminal-view:<terminal>"}'` has grown.
- `bridge` has no word for a place in a terminal's text. To find the cell of a word:
  - `bridge state '{"of":"terminal:<terminal>"}'` returns the rows, which give you the row and column of the word.
  - `terminal-view:<terminal>` returns `caret`, the left, top, width, and height of the cell that `cursor` names, in points from the corner of the terminal. From those values, you can find the size of a cell and the position of the first cell.
  - `bridge find` on `terminal.<terminal>` returns the size of the terminal. The `at` value of a press or a drag is a fraction of that size.
  - `on_words` in [annotations.drive](annotations.drive) does all of these steps. `with_alt` wraps that press or drag between `bridge hold '{"mods":"alt"}'` and `bridge hold '{"mods":""}'`.
- In a markdown file, no toolbar opens on a table, a code block, or a closed disclosure. Open the block's source first, then select text there.
- In a markdown file, typing over a selection edits the file. Typing over a selection starts a comment only in a seed or a review document.
- "Overall note" appears in the header only when the tile is wider than 720 points, whereas the review notes show the same button at every width. In the review notes, the button that removes a mark appears when the pointer is over that mark's card.
- After a relaunch, a document's tile can be off screen in the desktop row. Press that tile's row in the sidebar before you look for its controls.
- On a machine without an emoji font, the labels show as boxes.

## By hand

- **An offline outpost:** set up an outpost as [outposts.md](outposts.md) describes, mark a passage in an agent's terminal on that outpost, and take the outpost offline as that card says. The "Annotations" panel shows "<host> is unreachable" and no "Send all". The mark is still there when the outpost comes back.
