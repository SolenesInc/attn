# Eight more drive-attn features become cards with checks that run

The `drive-attn` skill describes attn feature by feature, for the people and agents who check a change on a live copy of attn. Eight more features now have a short card, with what a person or an agent can do and what surprises them, and a file of checks that `drive <feature>` runs. That makes 32 of the 45 features.

| Feature | Before | Card now | Checks that run |
| --- | --- | --- | --- |
| Agent launch | 34,099 bytes | 9,843 | 31 |
| Ledger | 33,851 | 8,571 | 22 |
| Notebook | 32,627 | 7,574 | 24 |
| Pull requests | 28,006 | 8,240 | 29 |
| Shared Codex | 20,090 | 8,798 | 11 |
| Diagnostics | 19,835 | 8,614 | 12 |
| Annotations | 17,757 | 8,100 | 17 |
| Agent tools | 15,614 | 7,956 | 19 |

Every check passed three times in a row, and then twice more on the newest build, except for one stop. There `wsctl`, the tool that the checks use, gave the busy daemon only 3 seconds to answer. The slowest of 9,349 answers took 9 seconds, so `wsctl` now waits up to 20. Each card was rewritten by a copywriter and then read against the code by an independent reader.

The top of the Ledger card on the product-map page, with the list of features beside it:

![The Ledger card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5f6ade8d6503bfbe0297f52e4331dab59ca2f3efd1488825902caf7e60e557b2.png)

The checks found 12 faults in attn. These matter most to a person who uses it:

- Merging a pull request from Home does not delete its branch, though the dialog says that it will.
- A pull request on which you asked for changes reads "Approved" and leaves the count.
- After a restart, the tile of a stopped agent looks like an agent at its prompt, and typing there does nothing.
- If a maintainer trims the event log while the seed notifications are disabled, those notifications never start again.

`s-wzntza` holds all of them with their causes, and each that gets in a person's way stands as "Known fault" on its card. This landing changes no product code.
