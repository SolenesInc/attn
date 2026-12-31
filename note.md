# A profile's id can no longer be confused with the name someone typed

Nothing a person sees or does changes, and the messages on the wire stay the same. What changes is which mistakes attn's code can contain.

A person or an agent can name a profile by its id or by its name, in any case: `Work`, `work` or the id. The daemon looks that word up and gets the profile's id. Until now both were plain text in the protocol, so code could hand the typed word to something that expected the id. That compiled, and it would then look for a profile that does not exist.

The previous landing gave the typed word its own type, `ProfileRef`. This one gives the id its own, `ProfileID`. Every profile, session, desktop, seed, event and result now carries that type.

```mermaid
flowchart LR
  typed["Typed word<br/>ProfileRef: Work"] --> resolver["Daemon looks it up"]
  resolver -->|"no such profile"| refused["Refusal"]
  resolver -->|"found"| id["ProfileID"]
  id --> out["Entities, events, results"]
  typed -. "does not compile" .-> out
```

For example, `attn session list --profile Work` sends the word `Work`. The daemon finds the profile and lists sessions by its id. Putting `Work` straight into a field that needs the id now stops the build, in Rust and in Go:

```
expected `ProfileID`, found `ProfileRef`
```

## Boundaries

- **A machine that another machine calls** may get an id for a profile it does not know. One function, `profile_named_by_home`, takes the calling home's word for it.
- **Inside the daemon**, functions that take a profile's id mostly still take plain text, the main way into the store included. A typed word reaches one only through a conversion that is visible in the code.
- **Display names** stay plain text.

While rebasing, three values in the new `module_palette.rs` tests needed the type too, and an import list in `screenshot_tour.rs` was merged by hand.
