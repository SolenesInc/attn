# Open attnx chats follow the release that attn downloaded

attn already put each new attnx release in place by itself. An open chat never noticed: its
process lived on for days, also through a daemon restart.

A chat now stores the release that it was started on. When attn has another one, the next message
starts it, once no run and no background command is going. The conversation goes on from the same
session file.

- Only while chats run the attnx that attn downloaded. An attnx from the `PATH` or from
  `attnx_chat_executable` stays as it is.
- A chat from before this change starts attnx again once.
- Codex, OpenCode and pi chats do not follow by themselves: they do not tell attn about each
  command or subagent that goes on after a turn, so a restart could end one.

Checked: two daemon tests, one of them with a command in the background, 10 of 10 with `-race`;
the first fails on the code before. The harness packages, the attnx, download and contract tests of
the daemon, and the lints pass.
