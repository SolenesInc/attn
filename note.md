Every text that attn hands an agent now sits in a folder that says who reads it, and a landing stops when an agent would get a text that is not meant for it. No agent reads a different word today: the texts of all 65,000 combinations of reader and settings are the same before and after.

Bots are permanent agents that you talk with in a chat. They have their own instructions, but they also get many texts written for other agents. Nothing in a file's name said so. On 27 December a change told all agents to do what other agents reasonably ask, while the bots' own text says never to act on such a message. Bots got both.

The folders are below `internal/prompts/content`:

| Folder | Who reads it |
| --- | --- |
| `bots` | A bot, in its chat and in its routines |
| `bot-workers` | An agent that a bot started |
| `agents` | Any other agent |
| `everyone` | All of them, for facts only |

```mermaid
flowchart LR
  bots[bots] --> bot[Bot and its routines]
  workers[bot-workers] --> worker[Worker of a bot]
  agents[agents] --> other[Any other agent]
  everyone[everyone] --> bot & worker & other
  agents -. 122 known cases .-> bot & worker
```

A new check works out which texts each kind of agent can get, over every setting. The 122 cases where bots or their workers still get a text for other agents are in a list, and that list can only get shorter. Each time bots get a text of their own, its line goes.

When you change a text, `go run ./cmd/prompt-editor surfaces --base origin/main` now names who reads it and what bots get in its place. The review skill for prompts then compares the changed rule with what the others read, which the check cannot do.

Two things are not possible yet, and the check says so when it refuses: attn cannot give bots a guide of their own, and at launch it does not know that an agent is a worker of a bot.
