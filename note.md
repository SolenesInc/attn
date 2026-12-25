# The Rust daemon launches and closes agents, runs plugins, and serves bots and artifacts

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing.

```mermaid
flowchart LR
  user[App or command line] -->|launch, close, reload, list| sessions
  phone[Phone] -->|open, type, comment| terminals
  subgraph daemon[Rust daemon]
    sessions[Sessions] --> terminals[Terminals]
    sessions --> plugins[Plugins]
    artifacts[Artifacts]
    crew[Bots and routines]
    updates[Updates]
  end
  artifacts -->|page, changes, comments| phone
  plugins -->|modules, worktrees| user
```

**Agents start and end.** The Rust daemon launches an agent in its terminal, closes it, reloads it and restarts its terminal.
A launch that is cut off is settled at the next start, and an interrupted close is finished then. Sessions can be listed,
shown, renamed and snoozed. What it still refuses is named in `unconverted.rs` of each feature, such as a close that compacts first.

**Plugins** are started, restarted, installed and removed, and their modules and worktree providers work.

**Artifacts** are pages that an agent publishes for the user, such as a prototype to try. They can be published, shown and
withdrawn, take comments, and open on a phone too.

**Bots and routines** can be listed, changed, set back and removed. A bot is a chat participant that the user sets up, and a
routine is work that it does on its own. A new bot is refused until chats are converted, and a routine cannot be run by hand yet.

**Phones** open terminals and modules' cards.

**Updates**: the daemon looks for a newer release, takes an agent's request to update, and carries the update out.

**Fixes from reviews** of the garden and of asks: an agent that waits for a seed no longer misses a close, and an amendment that
comes after an answer keeps the pictures of the ask.

**The Rust job on the Mac gets 180 minutes.** The daemon's optimised build outgrew the 60-minute limit.
