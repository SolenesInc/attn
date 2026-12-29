During a working chat run, heading-only reasoning stubs now fold into the live card above the composer instead of stacking down the transcript. The live card shows the newest heading as a single-line pulse above the current call, along with both call and thought counts, and pressing the card or `mod+alt+c` expands the folded stubs in place as compact one-line thought rows. Multi-sentence prose thoughts stay visible in the transcript unchanged and clear any older stub pulse beneath them.

OpenAI GPT-6 models emit short bold summary headings across long multi-step turns rather than prose reasoning, and they often emit those headings before intermediate commentary and tool batches. Keeping classification in the desktop app avoids any wire-protocol or database change while keeping historical chat logs lossless.

```mermaid
flowchart LR
  R["Reasoning row in working run"] --> H{"Heading-only stub?"}
  H -- "Yes (closes trailing ** / __ while streaming)" --> L["Fold into live card (anchored at stopTarget.entry)"]
  L --> P["Pulse shows newest heading; expand shows compact thought_row"]
  H -- "No (prose or heading + body)" --> T["Stay visible in timeline and clear stale stub pulse"]
```

Live GPT-6 working run with heading-only stubs folded into the live card above the current call:

![Folded heading-only stubs in live card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/baedca006d1b96e5040f4240f39facbbe1998326c54a24c0246046945065cde5.png)

Expanded live card revealing the folded heading-only stubs as compact brain-icon rows interleaved with tool calls:

![Expanded compact thought rows and calls](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8c080aa0e02b56bec3f9bdb05c90e5d4837a103350bcfafc5b98bc59d31b48ba.png)

Prose-thought working run unchanged, keeping multi-sentence reasoning visible in the timeline with no thought pulse in the live card:

![Unchanged prose-thought working run](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d13964fbcbcd42e1a46b88e7ab277968a0ae7b7afcfc0897476a41fe72d6f618.png)
