Browser tiles on Chromium (`browser_chromium_enabled`, off by default) now behave like the WebKit ones in five places:

- A page's `alert`, `confirm` or `prompt` raised by an agent's action goes to the agent, and leave-page prompts no longer appear.
- A page's navigation no longer takes the keyboard from the pane you are typing in.
- Agent commands sent while a page is still being created wait for it.
- An agent's click no longer opens your default browser because of an earlier Command-click.
- Closing the main window or pressing Command-Q ends attn after Chromium has started.

Each start on Chromium also stopped leaving a copy of attn.app in the temporary files. Copies already there stay.

The Chromium scenario activates attn for one step: a navigation took the keyboard only in the frontmost app.
