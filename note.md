Seven tests of attn's Rust daemon that need an outpost can now run on a Mac.

attn takes only Linux machines as outposts. Before it connects to one, it asks the machine for its system (`uname`) and for a login setting (`busctl`). In these tests, the home and the outpost are two daemons on one machine, and a stand-in for `ssh` runs the questions right there. On a Mac there is no `busctl`, so the outpost was refused, and each test waited a minute and failed.

```mermaid
sequenceDiagram
  participant H as home
  participant S as stand-in for ssh
  participant O as outpost
  H->>S: uname, busctl
  Note over S: before: runs them on the Mac, busctl is missing
  Note over S: now: answers "Linux x86_64" and "b false"
  S-->>H: a Linux machine
  H->>O: connects
```

Only what goes over the stand-in for `ssh` gets these answers. The outpost's own daemon still sees the real system. The older Go tests have worked this way for long. Nothing changes in attn itself.
