Every machine of a home now remembers its own last hour. While Machine health is on, a machine takes one reading of itself every 10 seconds: how many cores are busy, how much memory is used, and how much of each went to every agent. It keeps those readings in memory and writes nothing to disk.

Before this, attn knew only what a machine was doing at the moment you asked, so opening the Machines tile told you nothing about the minutes before. Nothing shows the readings yet. The next change draws them in the tile, as a picture of the last hour that is there as soon as you open it.

```mermaid
flowchart LR
  subgraph home
    H[home's daemon] -->|every 10 s| HR[(last hour, in memory)]
  end
  subgraph another machine
    O[its daemon] -->|every 10 s| OR[(last hour, in memory)]
  end
  App -->|asks about one machine| H
  H -->|asks over the bridge| O
```

Each machine records itself, so a machine whose connection drops keeps recording, and the app reads what it missed once the connection is back. The app names the newest reading it already has and gets only the ones after it.

- **Whose load it is.** A reading uses the same grouping as `attn machine ps`: an agent's group holds every process it started, and the CPU of processes that ended since the last reading. Agents of another profile count as attn, so they never show by name.
- **What it costs.** One reading takes about 0.2% of one core:

| Machine | Processes | CPU for one reading |
| --- | --- | --- |
| MacBook Air | 1,273 | 19 ms |
| 24-core Linux desktop | 422 | 23 ms |
| Linux VM | 399 | 26 ms |

- **What it forgets.** Restarting a daemon or turning Machine health off drops its readings.

## A Mac no longer counts a child's CPU twice

The landing also repairs an earlier change, which counts the CPU of short programs for the agent that started them. On a Mac, a program that had ended but that its parent had not collected yet read as zero CPU. Once the parent collected it, its whole life counted as new, so an agent's total could jump by many cores for one reading. A Mac now reads such a program's CPU as Linux does.
