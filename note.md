# The Rust daemon gets modules, surfaces, usage reports and delegation roles

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing. It brings the work of eight Builders together.

```mermaid
flowchart LR
  app[App] --> daemon
  cli[attn and agents] --> daemon
  subgraph daemon[Rust daemon]
    modules[Modules] --> programs[Programs of a module]
    modules --> tiles[Tiles and sidebar]
    surfaces[Surfaces] --> tiles
    crew[Crew] -->|frees a member when its session closes| sessions[Sessions]
    roles[Delegation roles]
    usage[Usage and vents]
  end
  usage -->|only when the user turned it on| ingest[attn's usage server]
```

## New in the Rust daemon

**Modules** are the user's own additions to the sidebar, the title bar and tiles. The Rust daemon checks and applies them,
runs their programs, keeps their data and watches their folders. A command that comes while a module's programs start waits
for them.

**Surfaces** are the pages that an agent or a script draws from attn's own controls. A script can keep one open, change what it shows, and hear what the
person answers.

**Crew members** can be started, closed, handed off and retired. One call starts a member and holds the lock for it, so two
starts at once never make two agents of one member. The Rust daemon knows no harness yet, the program that runs an agent,
so a start answers that the agent is not available. A handoff letter is filed even then, and says that no successor started.

**Delegation roles** can be read and changed from the app and the command line. Installing the workflow skill waits for the
harnesses and is refused until then.

**Usage and vents**: it records how attn is used once the user turns that on, without names or paths, and uploads it. Agents can vent about
what got in their way, and the user decides what is sent, kept or dismissed.

## Repairs

- **A slow PATH no longer stops file work.** A folder on the user's PATH can lie on a network disk that never answers. Fifteen places
  searched PATH on the 16 threads that all file work shares, so a few searches could stop all of it. They now run on a
  thread of their own, and a search on a shared thread does not compile.
- **Notes with damaged text no longer stop the daemon.** A stored suggestion could point into the middle of a character. Reading
  now drops such a suggestion, and lets such a comment thread look for its quote again.
- **Two writers of one note no longer make it loop.** When an agent wrote a file while the daemon wrote it, the daemon tried again
  without end. Now it stops, and the change it notices starts the next write.
- **Profiles are kept apart as in Go.** An app of another profile cannot type into a terminal that is just ending.
- **A rejected terminal host says what to do.** Before, only the log said that the program that holds the terminals had failed its check.
