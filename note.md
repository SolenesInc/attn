# A first sync between two machines no longer freezes

The first sync of a Notebook between your home and an outpost could crawl for a minute or more. In our tests with 5,000 small notes it no longer does.

Tried in turns, 32 times each on one computer:

| | Before | Now | With no limit at all |
| --- | --- | --- | --- |
| Took more than 25 s | 15 | 0 | 0 |
| Middle time | 24.7 s | 7.7 s | 7.4 s |
| Longest | not done after 150 s | 16.4 s | 16.1 s |

## Why it froze

A home and an outpost share one connection, the bridge. Files, terminal output and your keys all travel on it. The bridge limits how fast it sends files and output, so that no long queue builds up in front of a key you type.

It takes its speed from how soon the other side reports what it has read. When one report came late, the bridge slowed down. At the low speed each piece was read before the next one left, and in that situation the bridge never set its speed again. In a recorded sync of 89 seconds, it held data back for 84 seconds while nothing at all was on the way.

## What changed

With nothing on the way there is no queue, so waiting cannot make a key quicker. The bridge now asks that first:

```mermaid
flowchart TD
  A[A piece of data wants to leave] --> B{Is anything still on the way?}
  B -- no --> C[It leaves at once, and earlier waiting is forgotten]
  B -- yes --> D{Is it too early at the current speed?}
  D -- yes --> E[It waits]
  D -- no --> F[It leaves]
```

A small file whose stream closes before the other side has read it still counts as on the way for as long as sending it takes. Otherwise a hundred small files would leave together and keep a key waiting. How the bridge measures its speed is unchanged.

## What is left

- On connections of 1 MB/s and below, typing is slower than before while several large transfers run at once. In the worst simulated case, at 0.25 MB/s, a typical key takes 627 ms and took 415 ms. From 2 MB/s up we saw no such difference.
- A file can still stay slow when the other side paused for about 4 seconds and a stream of tiny files runs beside it. In a simulation at 10 MB/s, 2 MB then took 17 to 25 seconds, and less than one second before. The bridge had the same fault before, at other moments and more often.
- Beside a terminal that has stopped reading, a sync is as slow as it was.
