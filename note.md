# A module's screen may use 8 MB of memory, up from 4

The Workers tab of a bot is about to read up to 600 finished workers (s-38ymnz). It holds 2.2 MB then and peaks at
4.2 MB while the garden changes, as Luau's garbage counts until it is collected. At 4 MB attn stopped it.

Measured on oma (release, 24 threads at load 46 to 70, invented workers):

| Limit | Runaway screen, slowest cut (strings; one table) | Tab with 600 of 3,000 workers, 100 garden changes |
|---|---|---|
| 4 MB | 9 ms; not read | stopped, out of memory |
| **8 MB** | 26 ms; 8 ms | memory suffices, 4.2 MB at most |
| 16 MB | 95 to 100 ms; 17 ms | not needed |

- **Why not 16:** a screen that fills it with strings runs until the limit of one entry, 100 ms.
- **At rest nothing changes:** a tab with 200 workers holds 1.7 to 1.8 MB with either limit.
- **After the tile closes** its script is gone and its memory with it.
- One run of the tab was still stopped, for renders past 12 ms and not for memory. That is the tab's to solve before
  it lands.

`examples/modules/table/viewer.luau` and `luau.md` name the new number. One reviewer found no P0 or P1. The test
with the hostile tiles passes: the tiles that eat memory still stop, and their neighbor keeps running.
