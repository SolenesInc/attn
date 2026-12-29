# The Workers tab loads older workers as you scroll

A bot's Workers tab showed 200 finished workers and no more. Now the next ones load by themselves near the end of the
list, up to 600, and also in a search. The search finds the rest. No words, buttons or looks are new.

![320 older workers load while the list scrolls](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b8faef390cf1b549a5e899f0b8cc079d3b309e8bd5cf0142195ac6a72b0854e2.gif)

How it reads:

```
at work (200) ─┐
newest 100 ────┼─ asked again when the garden changes
changed ones ──┘
older pages ───── read once, 100 at a time, when fewer than 20 lines are left below
```

- **A finished worker is a short record.** Before, 400 full ones already filled the 4 MB of a screen's script.
- **A routine shows its total,** such as "250 workers", also while most of them are not read.
- **One that works or asks again** moves up at once, from any page.
- **The place you read stays** when workers start, finish or open again, and when a routine runs for the first time.
- **Another tab of the page** lets go of the records, and coming back reads anew. Until then a changed title of an
  older worker can be out of date.

## Why 600

The time of a render sets it, not the memory. Measured with 3,000 finished workers on oma at load 50 to 70 (24
threads), over 100 changes of the garden. attn counts a screen as slow from 12 ms and stops it after three.

| Held | Slowest entry | Top memory (limit 8 MB) |
|---|---|---|
| 600 | 8 to 11 ms | 3.2 to 3.5 MB |
| 1,000 | 10 to 18 ms | 4.3 to 4.6 MB |

This also corrects the receipt of the memory limit from `a5c6e3e9c2`: it said 4.2 and 4.7 MB, because the measurement
answered an ask for a few ids with 200 seeds.

## Proof

16 tests of the tab pass, nine of them new. 450 workers show once each while one starts and others finish or
open again. Three adversarial reads found that one ask could get another's former answer, a mark that stayed at
"Working", a routine's old name and a jump of the list. All are fixed. The last three have a test that fails without the
fix; the first needs an exact moment between two renders, which no test reproduces.

Known limits: at most 200 workers at work are read, and the row of a request (not of a routine) counts the workers read
so far.

Seed: s-38ymnz
