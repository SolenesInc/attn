# The harness contract test expects chats to take YOLO

Since the launcher's YOLO switch counts for chats, a chat harness that has more
than one permission mode says that it accepts YOLO. The daemon's contract test
still expected the old answer for Claude Code, Codex, agy, OpenCode and attnx,
and failed on `main`. It now expects YOLO for those five. Pi has only one mode,
so there is nothing to switch, and its row stays as it was.
