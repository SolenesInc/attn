Pi chats now reach attn through Pi's own MCP and `codemode` tool, instead of shell commands. attn's launch instructions, with the full map, sit once in Pi's system prompt, so a compaction no longer drops them.

```
attn → pi-acp → attn's launcher → pi + attn's extension
                                   ├─ registers this chat's attn server for codemode
                                   ├─ adds attn's instructions to the system prompt
                                   └─ ends the run and says why when either is missing
```

pi-acp drops the MCP servers a session names, so the server and its credential travel in the process environment, and the extension removes them before a shell can run. If Pi cannot connect the chat to attn, for example because `mcp.json` names another server `attn`, the message fails before any model request and names the setting to change. The next message starts a new Pi.

Trade-off: the user's own Pi extensions run in the same process and can read the chat's attn credential.
