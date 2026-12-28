# A bot's own chat and its routines have a prompt folder each

A folder in `internal/prompts/content/` says who reads its texts, and `make check-prompts` refuses a text that reaches anyone else. A bot has two kinds of chat: its own, where the user talks with it, and one for each routine, in the background. Both read `bots/`, so the check could not see when a text for one reached the other.

| Folder | Who reads it |
|---|---|
| `bots/` | Both kinds of chat |
| `bot-chats/` | A bot in its own chat |
| `bot-routines/` | A bot in a routine's chat |

For example, `bot-chats/bot-workers.md` tells a bot to answer the user with one short line and hand the work to a worker. In a routine nobody waits for that line. If a change gave a routine that text, the check now stops it: "bot-routine gets bot-chats/bot-workers.md, which is meant for a bot's own chat alone."

Six files moved. No agent gets another text: 73,728 launches, over every switch, are the same before and after. A text for routines about workers comes next, in `bot-routines/`.
