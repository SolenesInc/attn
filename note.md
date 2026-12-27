# Sixteen more of attnd's unit tests live in the crates below it

The fifth of the landings that take the unit tests out of the daemon's crate, so that a landing compiles the daemon once instead of twice. 51 of the 53 are out now. The last two are about the daemon's own list of commands and follow next.

- `attn-machine`: how processes are listed, what a machine that is not the home may be asked, printing, and which instance `attn instance clean` and `stop-app` are about.
- `attn-links`: where a command runs, and the messages that machines write to each other.
- `attn-network`: work that follows an HTTP answer, and the names in a line of code.
- `attn-adapters`: what a plugin says when it connects, and brout's document and its secrets.
- `attn-git`: what a plugin can make again in a checkout.

Nothing behaves differently, no stored form changes, and every moved test has the same name and body as before.
