# A profile named in a request can no longer pass for a resolved profile id

Many requests let you say which profile you mean by its id or by its name: `--profile Work`, `--profile work` and `--profile p-1234` all reach the daemon in one field. That field was a plain string, and so was a resolved id. Nothing stopped code from using a name someone typed as if it were an id, which would read or write under a profile that does not exist.

The protocol now has a type for the unresolved form, `ProfileRef`. The 60 request fields that accept a name or an id carry it. The functions that look a profile up take it and give back the id, so the compiler now stops code that skips the lookup.

```mermaid
flowchart LR
  A["--profile Work"] -->|ProfileRef| R{Resolver}
  B["app sends an id"] -->|ProfileRef| R
  R -->|id| S[(Store)]
  R -->|unknown or another profile| E[Refusal]
```

For example, `attn session list --profile work` sends `ProfileRef("work")`. The daemon matches it to the profile Work and reads that profile's sessions by id. Nothing you see changes: the same commands accept and refuse the same profiles, and the JSON sent and stored is the same.

One boundary is different on purpose. Another machine that runs attn for you may not know your profiles, so it cannot look one up. The home machine resolves the profile before it calls, and the other machine takes its word. That now happens in one named function, `profile_named_by_home`.

Fields that only ever take an id are still plain strings. The next landing gives resolved ids their own type, `ProfileID`, and from then on neither can stand in for the other.
