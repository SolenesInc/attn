A forked Claude session no longer gets a subagent back with more freedom than Claude Code's own library would give it.

attn has its own version of the library's function that copies a session's subagents to a fork. Each copy carries a small settings file. That file decides whether the subagent may use tools straight away when it is resumed, or is stopped and has to ask first. attn's version was too generous in two cases, and now stops the subagent as the library does:

- Another file is named for the subagent, such as `agent-a1.txt` beside `agent-a1.jsonl`. What that subagent launched is stopped too.
- The subagent names its launcher by something that is not text, such as `null`. attn read that as an empty name, and trusted it when a trusted subagent had the empty name.

```mermaid
flowchart TD
  A[Subagent of the source session] --> B{Another file named for it?}
  B -- yes --> S[Stopped: asks before it uses a tool]
  B -- no --> C{Started by the session,<br/>or by a trusted subagent named exactly?}
  C -- no --> S
  C -- yes --> D{Settings file holds only known fields,<br/>and nobody had stopped it?}
  D -- no --> S
  D -- yes --> K[Kept: goes on as before]
```

A copy also gets the right time when the settings file is a link or a folder: the time of the link or folder itself.

To check this, about 4,900 made-up sessions went through both the library and attn's version, and the results are now equal. The differences that remain are on input that Claude Code does not write. They are listed in `docs/internal/sdk-contract/transcripts.md`, and none of them gives a subagent more freedom.

Nothing in attn calls this function yet, so no chat changes.
