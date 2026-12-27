# Terminals keep your own shell when an agent restarts attn

On 27 December an agent restarted attn on ai-sandbox from its own shell. The daemon kept that shell's SHELL and PATH and gave them to every terminal: zsh instead of fish, and without the tools that the login puts on the PATH.

A daemon that is started from inside a session of its own home now takes SHELL from the account and PATH from what the account's login shell exports. An instance that an agent starts to test keeps the agent's PATH, because the real-app harness puts a folder there that stops real agents.

Not repaired by this: a home whose daemon already has the wrong SHELL keeps it when it updates itself. Stop it and start it over ssh or from a terminal outside attn.

Tests run: a new stack test, 5 times, that fails with the old behaviour, the other tests of daemon ensure, and all of attn-machine, attn-terminals and attn-foundation, on Linux. One separate reader found one fault, the harness's folder, repaired here. Not run on a Mac.
