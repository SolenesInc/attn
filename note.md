Agents running in a chat session now get concise inline presentation guidance at launch, while terminal agents no longer see chat-only presentation rules or the `chat_place` card tool.

Non-bot chat sessions render Markdown, Mermaid diagrams, and local images inline on both desktop and phone, so chat launches now tell agents to draw flows, architecture, states, and sequences directly in compact `mermaid` blocks (using commas instead of `;` in labels so phone Mermaid renders cleanly), show local screenshots and GIFs unchanged with `![alt](path)`, link files with `[name](path)`, and keep interactive prototypes and surfaces behind their own feature flags instead of falling back to `open`, `tell`, or a local web server. Chat sessions also receive a shorter ask-visuals block that omits duplicated inline Markdown rules and explicitly triggers diagrams for design choices even when a trade-off table is present.

Terminal sessions keep their existing launch instructions and file-path guidance byte-for-byte, and `chat_place` is now scoped strictly to chats across every discovery path: CLI shell hints, MCP `initialize` server instructions, and the `tools/list` description of `attn_record`. Bot chats, bot routines, and bot workers remain excluded from the new chat presentation and chat ask-visuals blocks.

How launch prompts and MCP tool discovery now route by session kind:

```mermaid
flowchart LR
    Session["Session launch / MCP call"] --> Kind{"Chat session?"}
    Kind -- "Yes, non-bot" --> ChatPrompt["Presenting in chat + shorter chat ask visuals"]
    Kind -- "Yes, modules on" --> ChatMCP["Shell hints, MCP initialize & attn_record include chat_place"]
    Kind -- "No (terminal / shared server)" --> TermPrompt["Existing file-paths + terminal ask visuals"]
    Kind -- "No (terminal / shared server)" --> TermMCP["Shell hints, MCP initialize & attn_record omit chat_place"]
```

Prompt sizes measured with `go run ./cmd/prompt-editor surfaces --base origin/main` (all hint settings on):

| Surface | Before | After |
| --- | ---: | ---: |
| `session/launch (tools, chat)` | 11,975 chars | 11,608 chars |
| `session/launch (tools, terminal)` | 11,825 chars | 11,825 chars |
| `session/launch (CLI, terminal)` | 22,546 chars | 22,426 chars |
| `MCP server instructions (all settings on)` | 4,072 chars | 4,034 chars |

In paired before/after chat evaluations (18 trials across 9 tasks covering flows, design-choice asks, screenshots, tables, file links, and showing references), pass rate moved from 12/18 to 18/18, with all 8 generated Mermaid diagrams rendering on both desktop and phone.
