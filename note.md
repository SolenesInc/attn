# Three faults of chats: "always" for inline code, a missing backup, a stuck bot

## An "always" for inline code no longer allows any code

Answering "always" to `deno eval 'x'`, `pwsh -Command 'x'` or `python3.12 -c 'x'` saved `deno eval *`, `pwsh *` or `python3.12 *`. From then on the agent ran any code in that interpreter without a card.

| The agent runs | Offered before | Offered now |
| --- | --- | --- |
| `deno eval 'x()'` | `deno eval *` | only the exact command |
| `pwsh -Command 'rm x'` | `pwsh *` | only the exact command |
| `python3.12 -c 'x()'` | `python3.12 *` | only the exact command |
| `python3.12 a.py` | `python3.12 *` | `python3.12 *` |

A rule of the wide shape that is already stored stays in the list, but it no longer allows a call that carries code. It still allows running a script file, as `bash *` always did.

I checked each program in the list for how it takes code, by running the ones on this machine (bash, zsh, fish, node, bun, python, perl, ruby, lua). That added `bash +c`, fish `-C` and shortened options, perl `-M`, `bun exec`, `python -m timeit` and `data:` URLs. The options of php, deno and pwsh come from their documentation, because those programs are not installed here.

Not covered: code that reaches an interpreter through a pipe (`echo x | bash` with a rule for `bash *`), and programs that start an interpreter, such as `uv run python -c`.

## The backup takes the chats along after a restart

The backup every six hours copied `chatlog.db` only once a chat was opened since the daemon started. After a restart with no open chat, each backup held `home.db` alone, and the rotation then dropped the older copies of the chats. Now the backup copies the file from the disk, as a home move does.

## A bot whose harness never started can move

When a bot's harness is turned off while the bot is being made, no harness holds its chat. A pick of another harness was then saved but never carried out, and every later pick was refused. The chat now moves. This needs the setting to change during the launch, because `attn bot new` already refuses a harness that is off. So it is rare, but it could not be undone.
