Repairs three red tests on main. They came with [c0192ad578](https://land-feed.caketroll.cloud/SolenesInc/attn/c0192ad), which made attnsync the sync engine of every daemon.

**What went wrong.** Each test puts a file at the same Notebook path on the home and on an outpost, with different text, to tell which machine a path opens. These are synced folders, so the two texts could never stay apart for long. The old engine took long enough to start that the tests were always done first. attnsync is quicker, and on a busy CI machine it brought the home's file over before the test looked. Nothing is wrong with the sync or with opening files.

**The repair.** The files that must differ are now named like `.report.tmp.pdf`. Notebook sync leaves such names out, so each machine keeps its own, however fast the sync is.

**Checked.** With a wait for the sync put into the tests, two of them failed every time before and pass every time now. The other stack tests and the tests in `rust/attn-testworld` that use an outpost were searched for the same mistake; none is left.
