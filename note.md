**A YOLO chat switched to Auto no longer keeps bypassing permissions when Claude refuses Auto.**

Claude Code has no auto mode on some models, such as Haiku, or under `disableAutoMode`. It refuses the switch and keeps the mode it has. Since 0e2d0baa45 that mode was `bypassPermissions`, so the chat showed Auto while commands ran unasked.

attn now asks for `acceptEdits` first, then `auto`. When `auto` is refused, the chat says so and Claude's calls wait on a card.

A chat this already happened to stays in bypass until you pick Accept edits or its Claude restarts.
