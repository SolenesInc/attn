When a shared Attnx server runs into its memory limit, the chat that was working on it now reads what was ended. A limit that you give one of those chats now works too.

attn can limit the memory of each agent (the experimental setting `agent_memory_limits_enabled`). With `attnx_server_enabled` on, all Attnx chats of a profile run in one server, so they share that server's limit. When Linux ends a program there, attn has to work out which chats were on the server. It looked at the name under which attn watches each chat. For Codex and OpenCode that is the server's terminal, but for Attnx it is the chat itself. Nothing matched, so nobody was told, and `attn session memory <chat> 2GB` was accepted and did nothing.

```mermaid
flowchart LR
  P[Linux ends a build] --> S[The profile's Attnx server]
  S -. before, no chat found .-> N[Nobody is told]
  S -- now, by the server's terminal --> C[The chat at work on it reads a message]
  L[A limit for one chat] -- now --> S
```

For example, the server may use 400 MB and a chat's build grows to 1.5 GB. Linux ends the build, the server and its other chats go on, and the chat that ran it reads "… on your shared server: all agents on it …" with the limit. An idle chat on the same server reads nothing. After `attn session memory <chat> 2GB` the server itself may use 2 GB until that chat closes, because Linux cannot tell the chats inside one server apart:

```
attn machine ps home --filter attnx-server
  … of 400 MB      before
  … of 2.0 GB +    after
```

A chat that has an Attnx process of its own keeps its own limit and its own message.
