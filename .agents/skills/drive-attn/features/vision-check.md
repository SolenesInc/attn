# Vision check

Vision check asks a model one question about an image and prints the answer. It lets an agent that cannot look at pictures itself check a screenshot, for example to see whether a button is blue.

- **People:** in their own shell, people run `attn vision-check`. Nothing in the app runs it.
- **Agents:** agents run `attn vision-check` in a shell. The map that attn gives an agent at launch does not name `attn vision-check`, and attn's tools have no function for it. As a result, agents find the command only in the list that `attn --help` prints.

## Differs

- **Harnesses:** `attn vision-check` always asks Claude Code, whatever harness the agent runs on. Because of that, an agent on another harness still needs Claude Code installed and signed in on its machine.
- **Which Claude Code:** the command uses the first `claude` on `PATH`. If none is on `PATH`, it checks `~/.npm-global/bin/claude` and then `~/.local/bin/claude`. It ignores the program that Settings names for Claude Code.
- **Outposts:** the command runs on the machine where it is called and reads the image from that machine's disk. It uses no daemon, so it also works when no daemon is running or the home is unreachable.
- **Cost:** each run is one model call that the user's Claude Code account pays for. The model is the first standard model that Claude Code lists, unless `--model` names another by its exact id. attn does not record the call, so **Settings → Costs** does not show it.
- **Limit:** the image can be at most 4,500,000 bytes once encoded as base64, which is 3,375,000 bytes on disk.

## Traps

- `attn vision-check` does not use the instance's stand-ins. Neither `ATTN_CLAUDE_EXECUTABLE` nor `ATTN_HEADLESS_TASKS=off` affects it, so `./attn vision-check` in the instance shell sends the image to a real model and costs money. Put a stand-in named `claude` first on `PATH`, as the checks do.
- The command trusts the file's extension and does not look at the file's bytes. A JPEG named `.png` goes out as `image/png`.
- When the image is too large, the error message says to capture it again with `--crop` or `--max-dim`. Those flags belong to a screenshot script in attn's own repository, so an agent that works elsewhere does not have them. The agent can make the image smaller with any other tool.
- When a call times out, the error message says "the query was aborted" and does not mention the timeout. The default timeout is 120 seconds.
- `--help` works only as the sole argument. Beside any other argument, the command prints "flag: help requested" and exits 2.
- With `--json`, a failed call still prints its reason as plain text on stderr and nothing on stdout. Check the exit code before you parse the output.

## By hand

- **A real answer:** this step needs a real Claude Code that is signed in ([Sign in to real accounts](../SKILL.md#sign-in-to-real-accounts)), and it costs one model call. Put that `claude` first on `PATH`. Pick a screenshot and ask a question whose answer you know, such as the color of a button. The answer is right, and stderr shows a cost above zero.
