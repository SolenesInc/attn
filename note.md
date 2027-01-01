attn can now collect what you and your agents say, as the first step of conversation search. Nothing searches it yet, and it is off unless you turn on the experimental setting `conversation_search_enabled`.

With the setting on, the home's event log gets one `session.message.added` for each message of a person or an agent, from chats and terminals, on every machine. The event holds the text with secrets redacted. Tool output, thinking and compaction summaries are left out.

**The transcript is the only source.** Live signals, such as an agent that stops or a chat that closes, only say "there may be more". attn then reads on from where it last stopped in that session, and saves the events together with the new place. A crash in between either saved both or neither, so no message is lost or told twice.

```mermaid
flowchart LR
  H["Hint: agent stops, run ends, chat closes, attn starts, setting goes on"] --> R["Read the transcript on from the saved place"]
  R --> S["Save the events and the new place together"]
  S --> L["Event log of this machine"]
  L -->|on an outpost, tried again until answered| HL["Event log of the home"]
  HL -.-> X["Search index, next landing"]
```

**A chat's log is deleted when the chat closes**, so attn reads it once more first. If that read fails, the log stays, and the next start of attn reads and then deletes it.

**Text does not stay in the event log.** Other events stay 30 days. This kind goes at the first hourly pass after every enabled listener has read it. An outpost that is away keeps its messages until the home has them.

What it costs, on copies of real data:

| | Setting off | Setting on |
|---|---|---|
| Daemon CPU while idle, 25 s, 12 chats | 0.10 s | 0.05 s, so no cost that shows |
| Closing a chat, median | 162 ms | 167 ms |
| First read of a 409 MB transcript | none | 1.6 s, once |
| Messages of the busiest day found in all transcripts | none | 8.6 MB, at most 2.4 MB in one hour |

Two things change with the setting off too. A compaction summary in a Claude Code transcript now reads as a compaction, not as something the person said. And `daemon.log` no longer holds the start of an agent's last message, only its length.
