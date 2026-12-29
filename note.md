# Nine more drive-attn features become cards with checks that run

The `drive-attn` skill describes attn feature by feature, for the people and agents who check a change on a live copy of attn. Nine more features now have a short card, with what a person or an agent can do and what surprises them, and a file of checks that `drive <feature>` runs. That makes 24 of the 45 features.

| Feature | Before | Card now | Checks that run |
| --- | --- | --- | --- |
| Telemetry | 17,883 bytes | 9,159 | 18 |
| Model calls | 12,865 | 8,647 | 19 |
| External MCP clients | 7,105 | 5,913 | 16 |
| Agent guidance | 13,994 | 7,247 | 12 |
| Vision check | 5,084 | 3,052 | 10 |
| Document store | 9,568 | 3,741 | 15 |
| Artifacts | 8,641 | 7,341 | 20 |
| Machines | 14,235 | 8,095 | 22 |
| Instances | 14,739 | 6,342 | 13 |

Every check passed three times in a row. Each card was rewritten by a copywriter and then read against the code by an independent reader.

The top of the Machines card on the product-map page, with the list of features beside it:

![The Machines card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2e16d2a7d89859651d7c6d502aa15d2981b91d00a3f651f46d8db2cc332eaa4f.png)

Two of the faults that the checks found are already fixed: `--help` after a full `attn doc` command deleted data, and the palette opened behind the dialog that pairs a program. The others stand as "Known fault" on their card when they get in a person's way, and `s-wzntza` holds them with their causes. This landing changes no product code.

The docs check now refuses a line in a check that starts with `!` and has no `|| _fail`. Bash ignores such a line when it goes wrong, so the check could never fail. Two were caught that way before this landed.
