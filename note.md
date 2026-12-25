# The Rust daemon runs a home with its outposts

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing.

```mermaid
flowchart LR
  app[App] --> home
  phone[Phone] -->|chats, terminals, asks| home
  subgraph home[Home: Rust or Go daemon]
    sessions[Sessions of all machines]
  end
  subgraph outpost[Outpost: Rust or Go daemon]
    agents[Its agents and terminals]
  end
  home <-->|bridge, dialed from either side| outpost
```

**A home and its outposts connect.** The home starts, shows, recovers and closes the sessions of its outposts, and an
outpost serves its home. A test compares every message between machines with Go's, so a Go and a Rust daemon can serve each other.
Typing into an outpost's terminal no longer holds the app's other commands.

**Phones watch chats**, run the command blocks of asks, and get a push that names the call which waits for approval.

**The daemon starts on a machine without certificates.** Only the calls that need them fail.

**Fixes from reviews** of sessions, terminals, conversations, pushes, phones and the monitor. Among them: a kept conversation can be
packed again after its files are gone, a late verdict no longer replaces a newer one, and an open message window gets new messages.

**About 440 more tests of the Go daemon now judge the Rust one too.** Their names no longer fit in one argument on Linux, so
the test script runs them in batches of 800.

Still missing: the sync of the Notebook between machines, and the hourly record of a machine's load.
