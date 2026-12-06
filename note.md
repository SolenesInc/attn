A run that has lasted 20 minutes is now in **overtime**: it may not end soon, so attn stops holding its mail for the turn's end. The inbox doorbell reaches Claude with the mod, shared Codex, Sigma and app servers that steer at the agent's next step, and the user's words reach Claude typed. A harness that takes no input into a running turn still waits, as before.

Overtime ends with the run (the agent's stop, Esc, the close) and at a daemon restart, after which a run still working counts its 20 minutes again. `attn agent msg` says when the recipient takes the message at its next step, and `attn state explain` and the daemon log name overtime and its cause.

Landed without an experimental setting, as the plot's D11 decides. `Monitor.RecordStopRefused` has no caller yet: the next slice, `claude-overtime`, calls it when a Stop hook refuses Claude's stop. The glossary lines for overtime wait on the user's approval and follow in their own landing.
