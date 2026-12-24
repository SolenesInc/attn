# Asks, reviews, automations and home moves now also exist in Rust

Nothing a person can see changes. attn's background program, the daemon, is being rewritten from Go to Rust one part at a time, and this adds five more parts. The Go daemon still does all the work: no app, package or release contains the Rust, and nothing calls it yet. The daemon's own conversion will be the first to use it.

The five parts are the ones that decide:

- what an ask means: which questions it holds, which answers fit, and the text an agent gets back
- what a review document shows of a repository, and what an edit made in it writes to disk
- when an automation runs, from its written definition, its schedule and its guard command
- how a machine swaps in the databases of a home that moved to it, and how it gives its own back
- which guide and command rules an agent reads

```mermaid
flowchart LR
  Go[Go code, running today] -->|prints its answers| V[Recorded answers]
  V --> C{Same?}
  Rust[Rust code, waiting] -->|answers the same questions| C
  Go --> D[The daemon people use]
  Rust -.->|later| D
```

The Rust has to behave as the Go does, down to the text of an error, because it will read the same files and the same databases. So the Go code answers a long list of questions, the answers are stored, and the Rust must give the same ones. For a home move, that includes killing the process halfway and comparing what is left on disk.

Take a schedule at 02:30 every day in New York. On the night in March when the clock skips from 02:00 to 03:00, that time does not exist. Both sides must pick the same moment for the next run, or an automation would fire twice or not at all on the day attn switches over.

In a few places the Rust differs on purpose, each written down beside the code. The clearest one: a schedule in a zone that once skipped a whole day, as Samoa did in December 2011, makes the Go search for the next run go round forever. The Rust goes on with the next day.

Comparing the two also found two faults in the Go code, where an interrupted home move lost files. Those were [fixed in a landing of their own](https://land-feed.caketroll.cloud/SolenesInc/attn/f72c6a7).
