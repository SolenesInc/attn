# A module can list and search the whole garden

A module's screen (a small program that draws a tile in attn) used to see only the seeds that agents work on now, plus the plot it was opened for. It can now ask for any seeds of its profile, closed ones included:

```luau
local found = store.of("attn").read.seeds({ search = "tap letter", worker_of = "iris", first = 50 })
```

- **What it can ask:** open or closed seeds, words that a seed must hold, and the seeds of all agents that one bot or one agent started, directly or through others. `first` says how many to read, up to 200.
- **What it gets:** the seeds, how many match in all, and an error when attn could not look. The first answer takes a moment, so the read gives nothing until then. When the question changes, as while someone types, the screen keeps the former answer until the new one is there.
- **It stays current.** When the garden changes, attn asks again by itself, but only while the screen is shown, and never twice at once for one question.

It uses the same search as attn's own garden. On a made garden of 10,700 seeds, a list took 14 to 26 ms and a search for a word in few seeds 30 ms. A word that stands in every seed took up to 0.4 s.

No screen uses it yet. The first will be the list of a bot's workers in the bot's details (`s-kna1k5`). On the phone, the read answers with an error until `s-ky8f5q` brings it there.
