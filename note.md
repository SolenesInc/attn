A closed chat that failed to reopen while its session file could not be read now reopens once the file is readable again, without restarting the daemon.

When a chat's SQLite session file fails to open, the chat log keeps the error (`Sessions.failed`) so background work does not keep retrying a broken file, and clears it only when something is explicitly asked of the chat (`Log::asked`). The reopen availability check (`Harness::has_log`) read the chat's head without calling `asked`, so one failed reopen left every later reopen refused with the cached error before launch was reached. Calling `log.asked(session)` before reading the head clears the cached error on the next reopen attempt while leaving `Sessions.failed` unchanged for background work and transcript reads.

This reaches only the chats of a bot's workers, because attn deletes the log of any other chat when it closes (`session_close.rs:433`).
