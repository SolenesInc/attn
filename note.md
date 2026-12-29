# Bots ask in plain language and show what they made

When a bot asked "Is this page good to publish?", it could name only a folder on the disk. Bots, their routines and their workers now read that they ask in plain language and put the thing itself into the question: the full text of an email, the picture, or the link to the published page.

Each kind of agent has its own rules for asking, chosen in `internal/prompts/session.go`:

| Who asks | Reads now | Read before |
|---|---|---|
| A bot in its own chat | `bot-chats/bot-ask-card.md`, with two more rules | the same file, one rule |
| A routine's run | `bot-routines/ask-card.md` (new, two rules) | the rules all agents share, about 1,000 words |
| A bot's worker | `bot-workers/worker.md`, first rule reworded | the same file |
| Any other agent | `agents/ask/rules.md` | the same, word for word |

A routine also no longer reads that it asks open questions in a plain sentence. The user cannot see a routine's run, so such a question reached nobody. That line now stands only in the text for the bot's own chat.

The user approved the words, after a trial with real agents in which every agent linked the published page.

The Go test of who reads which rules for asks and seeds is now a Rust test in `bot_worker_rules.rs`. Both failed on a bug planted by hand that gave bots the shared rules.
