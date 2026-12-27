# A change to a module keeps its program running

An agent can now start and stop a module's program. When a module changes, attn restarts each running program that the change touches, on the new files.

A module can bring a program along, such as one that fetches your messages. Before, only you could start one, and every change by an agent stopped it until you ran a command. Most changes to a module come from agents, so the module kept breaking. An agent can already run any command on that machine, so the rule protected little.

```mermaid
stateDiagram-v2
  [*] --> stopped: a module brings a new program
  stopped --> started: you or an agent start it
  started --> started: a push, a save or an undo changes it, and attn restarts it
  started --> stopped: you or an agent stop it
  started --> changed: an update of its plugin changes it
  changed --> started: you or an agent start it
```

For example, an agent changes the module `feed` while its program `adapter` runs:

```text
$ attn module push feed
feed: version 2 runs now
started again: adapter
```

The same happens after a save in the module's own folder and after `attn module undo`. A change that touches only a screen leaves the program running as it is.

What stays the same:

- A program that somebody stopped stays stopped, also after a push and after a restart of attn. The push then prints `not running: attn module start feed adapter`.
- A new program waits for its first start.
- When attn refuses a push, the version before keeps running with its programs.
- When an update of a plugin changes a program of its module, the program stops and waits for a start. That code comes from outside your own modules.
- A program that keeps crashing ends as crashed. The next push that changes its files starts it again.
