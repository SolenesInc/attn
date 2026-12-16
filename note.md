Two fixes to the macOS browser tile.

- A page or ad frame can no longer replace what the tile shows, or open anything, without a click or key press. As in Safari, a page's own `window.open` or scripted link to a new window now does nothing. An agent's `click` still counts.
- Cmd+Shift-clicking a link in the Asks sheet, the full Notebook or the full Garden used to open the tile hidden behind it. That surface now closes (the Notebook saves first). A popped-out tile closes nothing.
