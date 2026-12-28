# A bot's worker starts without a tile

A bot can hand longer work to another agent, its worker. That worker used to open a tile beside whoever started it, and it filled the sidebar, the queue and the phone. Now it works out of sight, and the bot is the one that hears from it.

| | Before | Now |
|---|---|---|
| Starting a worker | A tile opens on a desktop | No tile, in a terminal and in a chat |
| Sidebar, queue, Sessions screen, phone list | It has a row | It has none |
| Sounds and phone notifications | Like any agent | None |
| The ledger, `attn list` | It is listed | It is listed; Focus opens it beside the bot's chat, and **Close session** in the row's ··· menu ends it |
| The bot's `delegate` call | Answers after the worker's first turn | Answers once the worker is up, and says `off_desktop` |
| The supervisor's notice to the bot | Says that attn takes the worker to you after 5 minutes | Leaves that out, because it does not |

![The sessions list with three workers of a bot, and Close session in the menu of one](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8aae6b408627f880408e395668d43bcdca0b0e8a45b587973cbccda26a85b855.png)

What a worker harvests, a worker that exits before its first turn, and a worker that stops at a question only a person can answer all reach the bot, in every role.

Agents that no bot started, crew members and routine chats behave as before.

This holds for a worker on another machine too: the outpost knows no bots, so the home drops the turn that a worker's stop opens there.

Not in this landing: a question that a worker asks still reaches you, until the landing that hands it to the bot; the bot is not told when you close its worker; and a worker that runs `attn turn open` still opens its turn, which now shows on no list and rings no phone. The last two wait for words that you approve.
