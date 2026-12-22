Codex agents now read attn's whole list of what it can do, in terminals and in chats. Before, Codex showed them only its first line.

A Codex conversation that started without the list gets it once, just before its next prompt; one that already has a list keeps it until it compacts. A chat that exists today gets it when it next compacts. Your own `developer_instructions` now reach the model in attn's Codex terminals as well.

Reopening a Codex session right after closing it no longer fails with "unarchive Codex conversation …: EOF".
