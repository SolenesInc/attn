The desktop app now draws with a much smaller fork of Rune, the UI library it is built on. It opens its first terminal in little more than half the time and takes about 27 MiB less memory at rest. A few details look slightly different, and a key typed in an idle terminal shows about 1 ms later.

## Why

attn keeps its own fork of Rune, and each week it takes in what Rune's authors changed. The old fork had changed so much of their code that this merge would have met conflicts in 394 files. Most of those changes served nothing that attn uses today, or did what upstream has since done itself.

The new fork starts from upstream's code of 22 December and adds only what attn needs and upstream lacks. Where attn relied on something that only the old fork did, attn now does it itself.

```mermaid
flowchart LR
  subgraph Before
    U1[Upstream Rune] -->|weekly merge, hundreds of conflicts| F1[Old fork<br/>changes 414 files]
    F1 --> A1[attn's app]
  end
  subgraph Now
    U2[Upstream Rune] -->|weekly merge| F2[Small fork<br/>changes 165 files]
    F2 --> A2[attn's app<br/>with the few behaviours only attn wants]
  end
```

The fork's `main` moved by one merge commit. Its files are the new fork's, and its first parent is the old `main`, so every version that attn ever used can still be built.

## What you may notice

In both pictures, the new app is on the left and the old one on the right.

The settings dialog now has its border all the way round. The scroll bar lies over the end of the rows instead of beside them:

![Settings, new and old](https://land-feed.caketroll.cloud/m/solenesinc/attn/50f61723452816d6b6cb7dae1abb6781dee8338f07c11cbb673d11a3e45af1a9.png)

A diagram node with a colour of its own is darker, because upstream fits that colour to the shade of the plain nodes:

![A diagram in an ask, new and old](https://land-feed.caketroll.cloud/m/solenesinc/attn/2d5133f8494477444bd43762308a91c46f33d833458c571ab439ce8a6efa3917.png)

Menu rows are about 1 pt shorter, and the line under a mention written as code is fainter while the pointer is on it.

## Speed and memory

Both are release builds on one MacBook (M5, macOS 26.5), measured one after the other. Each number is a median: five runs for the first four, 320 keys for each echo.

| | Before | Now |
|---|---|---|
| Launch to the first terminal | 495 ms | **267 ms** |
| Memory at rest, one terminal | 132.8 MiB | **105.6 MiB** |
| Processor use at rest | 0.01% | 0.01% |
| Instructions while a terminal streams | **276 M/s** | 284 M/s |
| Key to its echo, idle terminal | **3.8 ms** | 4.5 ms |
| Key to its echo, beside a terminal that streams | 26.7 ms | **12.6 ms** |

An idle terminal's echo stays well under one frame of a 60 Hz screen, which is 16.7 ms.

## For whoever syncs Rune next

- A cold build of Rune must stay under 8 GB of memory, in place of 16. It peaks at 3.1 GB. `scripts/rune-build-peak` now builds Rune the way attn does, not upstream's own unit tests, which take 25.8 GB and which nothing here builds.
- The weekly sync now also runs the Mac scenarios, which drive the real app. During this work every browser tile was blank on macOS while all 2,600 tests passed, because no test sees what macOS draws by itself.
