Nothing changes for you yet. All Attnx chats of a profile can now run in one Attnx on each machine, instead of one Attnx for each chat. That needs an Attnx that no release has, so Settings does not offer it (`attnx_server_enabled`, off).

With it on:

- Chats keep running while attn restarts. When Attnx itself dies or hangs, attn starts another and the chats go on.
- When Attnx does not stop a chat, your unread messages stay with the chat, and the chat says why.
- Deleting a profile also stops its Attnx and removes its chats there, on this machine and on every outpost.

Bots and routines still use an Attnx of their own, and agents that Attnx starts by itself do not show up as chats yet. Both come next.
