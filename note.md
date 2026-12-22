Two changes after the review of Home's Sessions tile.

**A garden change costs a connected phone less.** With modules on, each garden write rebuilt every session for each phone. Now only asks and waits are built, from the garden read the phone needs anyway: 0.48 ms instead of 8.7 ms at 50 sessions and 1,000 seeds.

**One place gives a module's tile its keys back.** The per-panel returns from 957ff0e23a are removed, because 6fc0f8853 does it for every panel. New tests cover Home's Sessions screen: read a waiting seed, press Escape, and `j` moves on.
