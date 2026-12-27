# Keep a summary when a Codex, OpenCode or Pi chat goes back

When you go back in a chat, you can keep a summary of the turns that leave, written by the chat's own agent. Claude Code and Attnx chats could do that. Now Codex, OpenCode and Pi chats can too. Going back stays behind `chat_go_back_enabled`, which is off by default.

These agents cannot answer a question beside a conversation. So attn asks in the agent's own session and shows neither the question nor the answer in the chat. Going back cuts the session before that point, so the agent then forgets that it wrote anything.

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Agent as Codex, OpenCode or Pi
    You->>attn: Keep a summary
    attn->>Agent: a question, not shown in the chat
    Agent-->>attn: the summary
    attn-->>You: the summary, to edit
    You->>attn: send the changed message
    attn->>Agent: cut the session before the old message
    attn->>Agent: the summary and the changed message
```

What to know:

- **Tools.** While it writes, the agent may read and search. attn refuses anything it asks permission for. On YOLO an agent can run a command without asking: OpenCode did once, when the chat held a rule that told it to. attn then stops the summary and names the command. The command has run by then.
- **Cost.** The summary counts in what the chat used. Codex names no cost, so attn counts its tokens.
- **If you don't go back** after you asked for a summary, the agent still remembers that it wrote one. The chat does not show it.

Tried with real agents on a test instance: Codex, OpenCode and Pi each wrote an accurate summary in 3 to 9 seconds. Codex and OpenCode then went back with it, and told what they knew from your message apart from what they knew from the summary. Pi's going back with a summary is covered by the automated test with a stand-in for Pi.
