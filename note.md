# Asks rail: compact rows, more room between agents, put-away asks at the foot

The user compared the landed byline rail with prototype C and chose, over two asks with visual options (a-k2v9e1, a-rmspy9):

- **Compact rows inside agent groups.** `ListRow::compact()` uses the design system's existing `Size::Compact`: 26pt for one line, 44pt for two. Every other list keeps 32pt.
- **24pt between agents** (`Space::S24`). A group right under "Snoozed" or "Replied in the last day" gets no room above it, so the section name reads as its heading.
- **Snoozed and Replied at the foot of the rail** beside the ask (`List::foot`, a growing spacer in a scrolling list). Above the ask in a narrow window, they follow the open asks.
- **Every dimmed list row's title reads in `text_tertiary`**, app-wide: read notifications, closed ledger rows, settings that are off, offline openers and unreachable launcher hosts fade too.
- Agent and section names stay 12/400.

## Before and after

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/92fc3b3049faff28fdc8dce0bc37612687022345c47e3548ff9a7128e748a5ea.png)

![After, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d16932089bed2df5001d28384a2fb4d6c29a5fdfc68a433a5d027752ca235650.png)

![After, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c099e92453a7575b4bee42319677ddfef6001f069d1406755f256c03d268a83b.png)

![After, narrow window](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f5cee98d6642e1a8807be83fede3df6671c00bd9f615d294b69c3edfcc683307.png)

Read notifications, before and after:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1f7699d11ca8b605dcbd5d064ee710dbbcc03d8d7c63e009e0be82435451f250.png)

![After](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6966499040f46188f1fcecb338b7eb954eedfb003904adb9b94a135d9cd359b8.png)

## Checked

- All 3092 native wire tests, the attn-ui suite and clippy pass. The new wire test `beside_the_ask_snoozed_asks_stand_at_the_foot_of_the_list_below_the_open_ones` fails when the foot's spacer is removed.
- A full screenshot tour compared with `main`: the screens that changed because of this commit are the Asks screens and the screens with dimmed rows. Others differ only by commits that landed on `main` meanwhile.

## Review

Two Sonnet readers, one adversarial and one applying verify-tests and verify-docs. They are Anthropic models, as is the author, so this is not a cross-vendor check. Fixed from their findings:

- With no open asks, Snoozed and Replied stood at the foot under an empty rail. A foot with no rows above it now stands at the top, and the wire test asserts it.
- A selected dimmed row drew tertiary ink on the selection fill (3.28:1 in classic light). Lit and current dimmed rows keep secondary ink, as the garden's closed seeds already did.
- `List::foot`'s rows now always come last, and a doc comment that said `attributed` makes its rows compact now says to give it compact rows.
