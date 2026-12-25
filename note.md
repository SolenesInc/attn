# The Rust daemon gets a garden, asks, a crew and Brout

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing. Five features arrive together, because all of
them touch the same few files and each landing's checks take half an hour.

```mermaid
flowchart LR
  app[App] --> daemon
  cli[attn and agents] --> daemon
  subgraph daemon[Rust daemon]
    garden[Garden] -->|what open seeds point at| kept[Kept conversations]
    crew[Crew] -->|sessions named in letters| kept
    asks[Asks] -->|an ask about a seed| garden
    brout[Brout]
  end
  daemon --> store[(attn's database)]
  crew --> homes[Home folders in the Notebook]
  garden --> files[Seed files in the Notebook]
```

## The garden

The Rust daemon now serves seeds, beds, checks, waits, harvests, seed files and seed search to the app, the command line and
agents. Closing a session saves where it worked, so that its seed can go on in the same folder and branch, and removing a
worktree keeps the branch that an open seed needs. What the garden asks of a feature that is not converted yet is answered
as Go does when there is nothing there. So a wait that should resume an agent says that the agent cannot be reopened.

## Asks

It opens, amends, answers and closes asks, sends tells, applies the default of an ask that nobody answered, and checks and
watches the commands that an ask carries. An answer and the closing of its ask are written in one step, so an answer that is
sent twice is kept once. An answer waits in the agent's inbox: telling the agent about it comes with the conversion of
agents.

## The crew

It finds the members' homes in the data folder, gives each profile its Chief, shows the roster, and serves charters and
filed letters. A member can be set, renamed and moved, and the member's record and home change together. A rename from Keel to Alder makes
the folder `alder`, moves the files into it, and then writes the new name. If that write fails, the files go back.

The Rust daemon knows no harness yet, the program that runs an agent. So `attn crew create` and `attn crew set --agent`
answer that the agent is not available.

One thing differs on purpose: Rust draws an SVG icon that makes Go's renderer crash, so that icon is accepted instead of refused.

## Brout

It keeps the document and secrets of Brout, which picks the model for a request, lets the app and the command line show,
apply and test them, and serves Brout's own address. Two answers differ from Go: an outpost passes on Brout's answer only once it has all of
it, and a proxy setting that is not an address fails every call to a provider instead of only those that would take the proxy.

## Where two features meet

The Rust daemon keeps copies of agents' conversations and deletes a copy once nothing has pointed at it for a while. Until now that
stopped before it copied or deleted anything, because it could not read seeds. Now it reads the real seeds and the real crew letters. When a seed
cannot be read, it deletes nothing, as in Go: a copy could be the one that this seed needs.

## Sessions for tests

Many of attn's tests need a session before they check anything. The Rust daemon now accepts the command with which a test
records one without starting an agent, as the Go daemon does.
