# A bot whose agent does not start keeps its chat in the Rust daemon too

The Rust daemon that will replace attn's daemon now matches today's `main`: the Go it is converted from moved forward by one day. No app, package or release has it yet, so nothing changes for a person using attn.

Most of the day's changes were already in, because the people converting each part took them along. Three were missing.

**A start that fails stays in the chat.** When a bot's agent cannot start, for example because its program is not installed, the chat now keeps one card with the reason. Continue starts the agent again. If that fails too, the same card shows the new reason, so the chat does not fill up with cards.

```mermaid
flowchart LR
  A[Start the agent] -->|it does not start| B[One card with the reason]
  B -->|Continue| A
  A -->|it starts| C[The chat waits for a message]
```

A run that no agent ever read is now reported as failed. Before, it could be reported as ended.

**A bot's last line knows what it names.** The sidebar marks the seeds, agents and bots in a bot's line. The Rust side now finds them in the text and stores them with the line.

**A surface can list its files.** A phone may open only the files that a surface shows. The Rust phone code will ask for this list; that code is not converted yet.

The Go daemon recorded the new chat behaviour with Claude Code, Pi and attnx, and the Rust chats answer the same step by step. Seven older recordings of attnx had one outdated value each, and today's Go gives the new value too. The phone's new surface, card and draft files are not converted yet and stay off the list of converted files.
