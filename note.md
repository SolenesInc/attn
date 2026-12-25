# The Rust daemon reaches phones and other machines

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing. It brings the work of several Builders together.

```mermaid
flowchart LR
  phone[Paired phone] <--> home
  subgraph home[Rust daemon at home]
    mail[Agents' mail]
    automations[Automations]
    garden[Garden, asks, surfaces]
    machines[Machines]
  end
  machines -->|pairs, dials, updates, sends its copy| outpost[Outpost]
  automations -.->|starting a run comes later| mail
```

## New in the Rust daemon

**Phones** pair, reconnect and are revoked. A paired phone sees its profile's sessions, asks, drafts, garden and surfaces.

**Outposts** are the user's other machines that run agents. The home pairs, repairs, removes and updates them, dials them or
waits for their call, and reads how busy each one is. While the link is up, it keeps the outpost's copy of attn's data
current. The Rust daemon can be the home of an outpost, but not an outpost itself yet.

**Agents' mail**: an agent can write to another, read its inbox and ask what became of a message. Mail survives a stop of the
daemon and is never delivered twice. When mail, a deadline or a seed that is free again calls for it, the agent that tends a waiting
seed is brought back. No agent can be launched yet, so nothing is typed into one.

**Automations** can be defined, changed, enabled, listed, deleted and set back to an earlier version, and the app shows when
each would run next. Starting a run on its schedule comes later.

## Repairs

- **A deleted profile no longer shows up in a new window.** When a profile was deleted while a window was being filled with its
  content, the window showed the deleted profile. The daemon now fills it again with the profile that is left.
- **A chat is known as the sender of its commands.** A chat agent runs in no terminal, and the Rust daemon took its commands
  for a person's.
