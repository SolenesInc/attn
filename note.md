# A file on an outpost opens in a module, and the module's program runs there

A click on `/srv/cities.csv` in an agent's terminal on an outpost, or `attn open` there, now opens the Table module, as it does at home. Nothing is copied: `table.py` runs on the outpost, next to the file.

Here a shell on `attn-linux` opened a file of 150,000 rows that only that machine has. The table on the right is read by a process there:

![A shell on an outpost and, beside it, the table it opened, scrolled to row 118,196](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8e7fbb37bc93afd9417b11cd0015852ee9c04d7772a77212421dde9d6262b6b4.png)

## How a run finds its machine

The file of the tile decides. The home still applies everything the program writes, so data, results and limits are the same on both sides.

```mermaid
flowchart LR
  T[Tile with a file at the home] --> H[Home]
  U[Tile with a file on an outpost] --> H
  H --> P1[table.py at the home]
  H -- "one channel over the bridge" --> O[Outpost's attnd]
  O --> P2[table.py on the outpost]
```

```text
MODULE   PROGRAM   MACHINE      RUNS     STATE
table    table     home         always   running
table    table     attn-linux   always   running
```

- The process on the outpost starts at the first call from such a tile. The home sends only files that the outpost does not have yet.
- A stop, a change of the program's files, removing the module and a lost connection each end it. After a lost connection its open runs end `unknown`, and the next call starts it again.
- When it cannot start, the tile says what to do: "ai-sandbox is not connected. Connect it and try again." or "ai-sandbox has no python3, which this module needs. Install it there and try again."

## Numbers

Between two machines 8.6 ms apart, a page of 200 rows takes 13.4 ms (p99 19.0), against 1.6 ms at the home. Scrolling at 1,210 rows a second left no row blank in 3,069 frames. The idle process uses no CPU and 10 MB.

## What to know

- `ATTN_MODULE_FILES` of a process on an outpost starts empty and goes with the process. Module data is the place for what must last.
- A picture that a program makes on an outpost does not show in its screen yet.
- Programs that run every so often still run only at the home.
- A row that drags a file into another app drags nothing when its screen shows an outpost's file.

A video of an outpost, opened from a link with a start time, plays in a module's screen. That code runs only on a Mac, so its test `a_link_with_a_start_time_opens_the_modules_screen_there_and_plays` ran there by name.
