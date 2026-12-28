# The check that outside agents get only their own commands is green again

An outside agent, such as Claude on the web, reaches attn with a small set of commands. A check walks every other command and proves that an outside agent cannot call it, find it or read about it. That check was red on main, though nothing leaked.

The cause is a name. An outside agent answers one of the user's asks with `ask_answer`. Since bots answer the questions of their workers, a bot has a command of that name too, which takes other arguments:

| Who calls | Takes |
|---|---|
| An outside agent | `ask_answer({ask, answers?, note?, …})` |
| A bot | `ask_answer({ask, answer, reason})` |

The check looked for the bot's command by its name alone and found the outside agent's. For a name that both have, it now proves that the outside agent reads, finds and calls its own command, and that the bot's arguments are refused. Every other command must stay out of reach, as before.
