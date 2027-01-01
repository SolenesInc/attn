# Find what was said, also after the conversation closed

You and your agents can now search everything that was said in a conversation with `attn session search`. Until now a closed chat was gone: attn deletes its transcript, so only the session's name was left to search.

It is off by default. Turn it on with `attn settings set conversation_search_enabled true` or in Settings → Experimental. The app has no search for it yet. That comes in the next two landings.

```text
$ attn session search '"hello back"'
3 messages in 3 conversations

ag-a886b2  ledger-said (claude, closed), 1 message
  2027-01-01 04:04 agent: hello back
  cursor: v1:3132e1441926b800fb4322b7eeb0c4ab:24361:1
```

Each conversation is one result, with its best message. What you said ranks above an agent's progress lines. When no message has every word, attn shows those with the most and says so. `attn session transcript <id> --before <cursor>` reads on from a match while the transcript still exists.

## How it works

The previous landing made attn publish one event for each new message. Now a listener on the home saves each of them in a database of its own, `said/said.db`. It never reads a transcript, so closing the agent or switching its machine off loses nothing that was published.

```mermaid
flowchart LR
  A["Chat or terminal"] -->|"one event per message"| E["Event log of the home"]
  O["Outpost"] -->|"sends when the home is reachable"| E
  E --> L["Listener saves the message"]
  L --> S[("said/said.db")]
  S --> Q["attn session search"]
  F["attn conversation forget"] -->|"deletes the words first"| S
  H["Hourly job"] -->|"deletes words whose days ran out"| S
```

- **How long words stay:** as long as the session is live, and 30 days after it closes. `conversation_search_days` changes that, from 1 to 365. The words of a deleted profile go within the hour.
- **Forget** deletes the words also when an open seed still keeps attn's copy of the conversation. A message from before the Forget that arrives later, such as from an outpost that was away, is dropped.
- **Profiles:** a search covers one profile. An agent finds only what was said in its own.
- **What is not saved:** tool calls, their output and the summaries that a harness writes. attn redacts the secrets that it recognizes, but a password in a plain sentence is saved. attn logs no search words.
- **No backup:** attn's database backups leave `said.db` out, because 12 copies of it would be large. It does move with the home.

Agents are offered the search only while the setting is on, and a line in their instructions then tells them to search before they ask you what was decided.

## Speed

Measured through the daemon on a copy of five weeks of real conversations from one machine: 36,611 messages in 2,188 sessions.

| What | Measured |
|---|---|
| Saving all of them once | 12 s |
| Size of `said.db` | 50 MB for 24 MB of text |
| A search for two words, median | 13 ms |
| A search for `the`, the slowest case, median | 65 ms |
