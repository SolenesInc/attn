An attn daemon on another machine (an outpost) can now run a module's program for the home. Nothing uses this yet, so nothing changes for a person: today every module program still runs at the home. The home's side is the next step (seed s-p2sppn), and then a program can run on the machine where its file or tool is.

The home opens one channel on the bridge for each run of a program. It names the program's files by their hash, and the outpost asks only for those it lacks. The program runs in a folder of its own, and its lines go both ways in order.

```mermaid
sequenceDiagram
    participant H as Home
    participant O as Outpost
    participant P as Program
    H->>O: start (command, files by hash)
    O->>H: need (hashes it lacks)
    H->>O: file, file
    O->>P: starts it in its own folder
    O->>H: started (pid)
    H->>O: in "one"
    O->>P: one
    P->>O: heard one
    O->>H: out 1 "heard one"
    H->>O: stop
    O->>P: closes its stdin
    P->>O: goodbye
    O->>H: out 2 "goodbye"
    Note over O,P: process, record and folder are gone
    O->>H: ended
```

A program never runs twice at once on an outpost. When a second start arrives while the first process is still ending, the second one waits until nothing is left of the first. If a third start arrives in that time, the waiting one is refused and told why.

The outpost's daemon owns the end of the process, not the bridge. So a program that ignores its closed stdin is killed after three seconds also when the connection to the home drops in between.

For now a closed channel ends the program. A later step (seed s-t61wrr) will keep a program running through a short break of the connection. The numbers on the lines are there for that step.
