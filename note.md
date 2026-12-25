# The Rust daemon has settings of its own

The Rust daemon, which is still in no app and no release, now reads, checks and saves settings. Until now it sent the app one fixed list of settings on the first screen and refused every change.

A setting is a value that someone picks, such as the hours between two backups or the favorites of the browser tile. Each belongs to one place: the machine, or one profile on it. The core of the daemon stores them, but it does not know what most of them mean, so each feature says which values it accepts and what it does after a change. This picture shows who does what when the app changes one:

```mermaid
sequenceDiagram
  participant App
  participant Core as Core (settings)
  participant Owner as Feature that owns the setting
  participant Store as Database
  App->>Core: set backup interval to 2h
  Core->>Core: may this client change it?
  Core->>Owner: is "2h" a value you accept?
  Owner-->>Core: yes
  Core->>Store: save
  Core-->>App: saved, with all settings as they are now
  Core->>Owner: it changed
  Owner->>Owner: move the next backup
```

A refused change gets the same kind of answer as a saved one: the reason, and all settings as they still are. That is how the app's switch jumps back to where it was.

Most features are not in Rust yet. When only such a feature can check a value, or when a switch would turn such a feature on, the daemon refuses and names the setting, instead of accepting something that nothing follows. Every other switch is saved and shown, and its feature will read it when it arrives.

Three more things changed at the start of the daemon:

- When a home's systemd unit starts while a daemon runs already, the new one now waits for it to end and then takes over. It used to exit.
- A daemon that fails to start takes its socket away again. The socket file means "you can connect", so one left behind sent commands to nobody.
- On a Mac, the daemon now looks for programs where a terminal would, also when the app starts it.

It also closes three bugs that the review of main found: an app that shows no profile now gets its notifications and terminal bindings, a step that belongs to the whole daemon goes on when its home moves away, and a running clean-up of worktrees ends when that happens. No test covers these three yet: reaching them from outside needs a home that moves or an outpost, and neither is in Rust.
