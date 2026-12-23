Every command of the Unix socket now has one registration too, and the switch in `handleConnectionContext` is gone. With this, no command of the daemon is served by a switch.

- `onSocket` runs a command on its connection. A registration that says recovery refuses a command is honoured on this route as well; none says so today.
- `daemonlint` now also checks raw store reads inside a registration's own function.
- Behaviour does not change.
