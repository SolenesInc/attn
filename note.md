Every daemon command is getting one registration that says how it runs. This landing adds the registry (`internal/daemon/command_registry.go`) and moves about 230 commands of the app route into it. The rest of the app switch and the socket route follow.

- A registration names the way a command runs, whether recovery refuses it, and its handler. Behaviour does not change.
- `daemonlint` fails a registration that names no command, does not say what recovery does, is never called from `registerCommands`, or serves a command twice. The permission comparison covers the switch and the registrations together.
- Three wire tests pin the order of a client's commands. They passed on the commit before the move as well.
