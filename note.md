Plugins that start slowly are no longer killed. The supervisor killed any plugin that had not connected 5 s after it started and restarted it with the same 5 s. On a busy machine a bun start can take longer than that, so every start was killed, the plugin never came up, and nothing reached daemon.log. That was the flake in `TestAnInstalledServerPluginKeepsConversationOwnershipThroughRegistrationAndRestarts`.

The 5 s grace now counts only from a lost connection, as the plugin guide already promised. Replace and update keep their 15 s connect deadline and roll back. daemon.log now records each plugin exit and each kill of a plugin that stayed disconnected. Trade-off: a plugin that hangs before it ever connects stays **starting** instead of being restarted and parked.

Proof: a `bun` that waits 6 s before running fails 0/2 on `origin/main` (accept timeout at the gate, daemon.log silent) and passes 2/2 here (`paired-slow-plugin-start.sh` on seed s-zf0fn8).
