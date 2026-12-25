# The Rust daemon runs automations, routines and delegations, and moves the home

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing.

```mermaid
flowchart LR
  schedule[Schedule or review request] --> automations
  agent[Agent] -->|delegates work| delegations
  subgraph daemon[Rust daemon]
    automations[Automations] --> launch[Launch of an agent]
    delegations[Delegations] --> launch
    routines[Routines of bots]
    move[Move of the home]
  end
  launch --> session[Session with its seed and checkout]
  move <-->|copy, commit, roll back| other[Other machine]
```

**Automations run**, by hand, on their schedule or for a review request. A run claims its work, prepares its checkout and starts
its agent once. A run that a stop interrupted goes on at the next start.

**Delegations start and are handed over.** An agent gives work to another agent in a worktree or checkout of its own, on this
machine. A start on an outpost waits for the bridge between machines.

**Routines** hand their result back to their bot as a card. Chats do not run in this daemon yet, so a routine's run still waits for them.

**Agents come back.** After a stop of the machine the daemon starts the agents again whose terminals it ended. A closed session
opens again, also when its worktree was removed, and a session can compact its conversation before it closes.

**Phones** get pushes, and a prompt typed on a phone reaches its agent. Programs can be paired to send as the user.

**The home moves between machines**, and can be rolled back. At every step at most one machine runs the home. For now every
move is refused, because the Rust daemon does not sync the Notebook yet.

**A session can start by the name of its repository**, on the machine that the repository is pinned to or the least busy one.

**Fixes from reviews**: what belongs to a profile reaches only a client that is still on it, and a client's last commands are
carried out after it leaves.

**About 400 more tests of the Go daemon now judge the Rust one too.** Most waited for agents that launch and close.

**The daemon's optimised build takes a third of the time.** It compiled on one core.
