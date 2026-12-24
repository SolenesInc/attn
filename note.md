# The engine that runs agents' scripts now also exists in Rust

Nothing changes for anyone using attn today. The running daemon is written in Go and still runs every script with its Go engine. This landing adds the same engine for the Rust daemon that will replace it.

Agents can send attn a short JavaScript program instead of one command at a time. Each script runs in its own process, with limits on memory, stack and work. The process has no access to attn itself: to run a command, it writes a line to the daemon and waits for the answer. The daemon decides whether the command is allowed.

```mermaid
flowchart LR
  subgraph today [Today]
    GD[Go daemon] <-->|"commands and answers, one JSON line each"| GC[Script process, Go engine]
  end
  subgraph later [The Rust daemon, not shipped]
    RD[Rust daemon] <-->|same lines| RC[Script process, Rust engine]
  end
  C[(159 recorded scripts)] --> GC
  C --> RC
```

Both engines wrap QuickJS, a small JavaScript interpreter. To keep them alike, a file records 159 scripts with the answers the Go engine gave, and the tests of both languages run it. For example, one script calls itself forever. Both engines must stop it with "the script stopped: it reached its stack limit of 512 KB". A change to the recorded scripts, or to the JavaScript that attn loads before each script, now runs the Rust tests before it lands.

The two are not identical in one way that a script could notice. They count memory a little differently, so a script that keeps allocating stops within 5% of the same point. A script that frees most of 200,000 or more objects and then takes a 45 MB buffer stops only in Rust.

How deep a script can recurse depends on the processor more than on the language, for the same 512 KB of stack:

| Processor | Go | Rust |
|---|---|---|
| x86-64 | 694 calls | 695 calls |
| Apple silicon | 478 calls | 486 calls |
