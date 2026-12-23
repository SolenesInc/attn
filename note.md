Every command of the app route now has one registration that says how it runs. The switch in `handleClientMessage` and the table in `command_meta.go` are gone. The socket route follows.

- A command that waits its turn for a terminal or a session names that order in its registration. A command that picks its way from the message names the function that picks.
- A handler that runs beside the client no longer starts its own goroutine.
- Behaviour does not change. A command that only the Unix socket serves, sent by the app during recovery, now gets "unsupported command" where it got "daemon_recovering".
