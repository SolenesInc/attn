# The shared Attnx server, checked in three more situations

With `attnx_server_enabled` on, all Attnx chats of a profile share one server. The setting is still off by default, and nothing in attn changes here. These tests pin down three things that the chats rely on:

- **No process of its own:** a chat on the shared server starts no harnesshost, the helper process that the agent of an Attnx chat runs under without that server.
- **A command is not run twice:** when the server hangs and you stop one chat, attn replaces the server. Another chat that was running `bash` then shows that command as interrupted, its agent is told that the command may have done part of its work, and its run goes on.
- **One reason, which goes away:** when a newer Attnx wrote the database, the older one cannot start. The chat that you wrote to says what to do, the other chats stay as they were, and attn's list of agents gives the reason until the server starts again.
