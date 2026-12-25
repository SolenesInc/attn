The Rust daemon now answers nearly everything about desktops, tiles and files: it reads, writes, watches and searches the user's folders, opens files in tiles and in the app, shows and saves the documents of tiles, reads review documents with their language servers, and runs `attn tile`, `attn browser` and `attn callout`. Before, it refused all of these. The app and every release still run the Go daemon, so nothing changes for a user yet.

Three paths carry most of it.

**Reading and changing files.** A path comes from a client, so it is resolved and checked on a thread of its own, never on the shared file threads that a slow disk could fill. Links are followed first, and the check runs on where they lead. A folder is watched only while someone looks:

```mermaid
flowchart LR
    C[a client asks to watch] --> W{already watched?}
    W -- no --> O[open one watch]
    W -- yes --> S[share it]
    O --> E[changes go to who asked]
    S --> E
    E --> G[client leaves or turns to another profile]
    G --> P{asked for by anyone, or a Notebook folder?}
    P -- no --> X[the watch ends]
```

**Asking an app.** A picture of a tile, a press in it, a browser page and a callout need the app. The daemon asks one app under a new id and takes the answer only from that app:

```mermaid
sequenceDiagram
    participant G as agent
    participant D as daemon
    participant A as app
    G->>D: attn tile shot tile-3
    D->>A: tile_request, id 7f3…
    alt it answers
        A->>D: tile_result, id 7f3…
        D->>G: file, width, height
    else it disconnects or takes too long
        D->>G: refusal that says which
    end
```

An answer that an app sent just before it closed still counts, as in Go.

**Files as tickets.** The app opens a file by an address that works only on its own connection and only for the version of the file that it was given.

These wait for other features and are refused by name until then: starting an agent that sets a language server up (delegation), comments on artifacts (inbox), and every file on another machine (bridges). Tile commands on a module's tile refuse until the modules run.

Five readers who did not write the code read each part beside its Go. They found three defects that users would have met: a document outside the Notebook that was open for editing did not hear of a change from outside, `attn review answer` never found its question, and reading code used the shared file threads. All are fixed, and the first has a new test. 30 more Go tests now judge the Rust daemon. In a trial with the coming command that registers a test's session, 18 further ones passed, that new test among them. The rest stop at the first step that starts an agent, runs a module or pairs a machine, and join as those features land.
