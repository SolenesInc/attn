A bot with a long memory no longer reads all of it at the start of every conversation. It reads the facts that were saved or changed last, up to 20,000 characters (about 60 facts), and searches for the others when it needs them. A shorter memory works as before: the bot reads every fact.

Until now there was no limit. With 2,500 facts, each new conversation, each routine run and each compaction started with about 240,000 tokens. Now it is about 13,000.

```mermaid
flowchart LR
  M[(All facts)] -->|"short: every fact"| C[Conversation starts]
  M -->|"long: the newest, up to 20,000 characters"| C
  C -->|"bot memory search"| S[Up to 20 facts, best match first]
  M --> S
  C -->|saves a new fact| K[Saved, with up to 3 similar older facts]
  K -->|same thing?| F[The bot corrects the old fact and removes the double]
```

The bot is told how much it does not see:

> Your memory holds 2500 facts, and only the 74 saved or changed last are shown here. The rest are still in memory and can be found with `bot_memory_search`.

The search matches words, and other forms of an English word, in a fact and in the user's words behind it. It does not match meaning, so the bot is told to try related words. Anyone can run it from a shell too:

```console
$ attn bot memory search "Ticket to Ride score" --bot Iris
1833. User's highest Ticket to Ride score is now 132 points (previously 124); they keep improving. (the user said “I just got my highest score in Ticket to Ride - 132 points!” on 2026-09-22)
...
```

Nothing is removed or shortened. The Memory tab still shows every fact.

The trade-off is that a bot can miss a fact it did not think to search for. We asked two models the same 36 questions about a memory of 2,500 facts, once for each question:

| Passed, of 36 | Every fact given | Newest facts and a search |
|---|---|---|
| Opus 5.6 | 36 | 36 |
| Sonnet 5.6 | 36 | 35 |
