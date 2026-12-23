Agents landing on attn now write notes meant to teach you the change, with the screenshot, clip or diagram that fits it.

attn's own landing instructions (the `land-on-main` skill) asked for "one or two sentences" and called a clip optional. A repository's instructions win over the shared `land guide`, so the guide's advice on pictures and diagrams never reached attn. The skill now points to the guide for the note, and keeps only what is attn's own: where its feed is, and how to record the macOS app.

```mermaid
flowchart LR
  subgraph Before
    s1["land-on-main skill: one or two sentences"] -->|"wins over"| g1["land guide"]
  end
  subgraph Now
    s2["land-on-main skill: feed address, app recording"] -->|"defers to"| g2["land guide: how to write and show the change"]
  end
```

The new guide text ships with land 0.15.0. An agent on an older `land` still gets the old guide.
