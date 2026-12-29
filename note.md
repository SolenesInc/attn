# A module can show one whole seed

A module's screen can now show everything about one seed: its text, checks, log, children, the plots above it, related seeds, references and files. The screen gives the seed's id and attn does the rest, including keeping the page current while someone looks at it.

Until now a module could only list and search seeds, which gives a short summary of each. A module that wanted to open one of them had nothing to show.

```lua
local answer = store.of("attn").read.seed("s-7k3f9m", { notes = 20 })
if answer == nil then
	return ui.text("Reading…")
elseif answer.error then
	return ui.text(answer.error)
end
return ui.text(answer.seed.title)
```

The answer is `nil` only until attn has read the seed once. An id that does not exist, or that belongs to a seed of another profile, gives an error and nothing of that seed.

## How the page stays current

Seeds change all day, because every agent writes to them. Reading the whole seed again after each change would be wasteful, so the daemon now says which seeds something happened to. The app reads again only when that is the seed on screen, or one that the page also names, such as a child.

```mermaid
sequenceDiagram
    participant S as Module's screen
    participant A as App
    participant D as Daemon
    S->>A: read.seed("s-7k3f9m")
    A->>D: give me this whole seed
    D-->>A: the seed, its log and its links
    A-->>S: draws the page
    Note over D: an agent writes a note on another seed
    D-->>A: something happened to that other seed
    Note over A: not on this page, so nothing is read
    Note over D: an agent writes a note on s-7k3f9m
    D-->>A: something happened to s-7k3f9m
    A->>D: give me this whole seed
    D-->>A: the seed with the new note
    A-->>S: draws the page again
```

When the connection to the daemon drops, the page keeps what it showed and is read again once the connection is back.

## Limits

- A screen gets the newest 50 entries of the log unless it asks for another number, up to 1,000. The answer also says how many there are in all.
- Files come with their name, size and path. Their content is not read.
- A module can only read a seed this way. It cannot change one.
- On the phone the answer is always an error for now.
