# The Mac runner tests an ask's commands with a modern bash

Five tests that run a command from an ask in a terminal failed on GitHub's Mac runner, with today's Go daemon and with its Rust replacement alike. They pass there now. Nothing changes in the product.

Before attn types a command into a new terminal, it waits until the shell shows that it is ready for input. A bash from version 4.4 on shows it at its first prompt. macOS ships bash 3.2, which cannot, so attn falls back to a wait of two seconds. The tests run on a clock that only moves when a test moves it, so that wait never ended and the command was never typed.

| Shell | How attn knows that it is ready |
| --- | --- |
| bash 4.4 or later | the shell says so at its first prompt |
| bash 3.2 of macOS | after a two-second wait |

The runner now installs a current bash before it runs these tests. One test puts its own script in front of the shell, and that script named macOS's old bash by its path. It now starts the bash that the machine finds first.

The two-second wait stays for anyone whose shell is the old bash.
