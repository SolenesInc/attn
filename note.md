A seed's closed tender that ran on a plugin harness could be marked blocked right after a daemon restart, with "agent is not installed here" written over the real reason and a second critical notification. attn's resume now waits for the plugin to register, as a launch does.

A plugin that takes longer than the 60 s start window to register is still reported as not installed.
