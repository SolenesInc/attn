# A module's program on an outpost lives through a closed link

A module is a folder that adds screens and programs to attn. When its tile shows a file on an outpost, a machine paired with your home, the module's program runs on that outpost, next to the file. Until now a link that closed ended that program, and whatever it was doing ended without an answer.

Now the program keeps running. When the link is back, the home finds the same process, and work that was under way ends with the program's own answer, once.

While the link is silent or away, the tile says so in the same strip that a terminal has. Look at the foot of both tiles, a terminal and a table on the same machine:

![A terminal and a table of a file on attn-linux, both saying that it is unreachable](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c6d2f3ae09f3155ebf5653865db80ef93e60a0cbc5994b5798cdf337e78a894a.png)

## One cut, step by step

```mermaid
sequenceDiagram
    participant Tile
    participant Home
    participant Outpost
    participant Program
    Tile->>Home: run a command
    Home->>Outpost: line 7
    Outpost->>Program: line 7
    Note over Home,Outpost: the link closes
    Tile->>Home: another command
    Home-->>Tile: refused, the machine is not connected
    Program->>Outpost: the answer to line 7
    Note over Outpost: keeps the answer
    Note over Home,Outpost: the link is back
    Home->>Outpost: attach, I have your lines up to 4
    Outpost->>Home: line 5, the answer
    Home-->>Tile: the answer
```

The outpost owns the process, and the link only carries its lines. Both ends number their lines and keep each one until the other end has it, so nothing is lost or handled twice. While the link is away the outpost reads no further than one line, so a program that writes a lot waits instead of filling memory.

## When the program does end

- You stop it, or change its files. If the link is away, open work ends as unknown at once, and the process ends when the link is back.
- attn restarts on either machine, the outpost leaves its home, or the home removes it.

If the program is gone when the link returns, open work ends as unknown, because the program ended before it answered. attn cannot tell whether that work was done, and does not repeat it.

## What it takes

Measured between two machines about 9 ms apart, on a build shortly before the last review fixes. The same process answered before and after each time.

| The link or the home was away | The next command answered, after it was back |
|---|---|
| Link, 10 s | 0.01 s |
| Link, 5 min, new connections hang | 0.9 to 1.3 s |
| Link, 5 min, new connections fail at once | about 30 s |
| Home's daemon frozen for an hour | 0.23 s |

The 30 s are the home's wait before it dials again, which can grow to 128 s. This change leaves that wait as it was.
