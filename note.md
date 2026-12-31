A test that stores a terminal host and then runs it no longer fails now and then with "text file busy". It turned `main` red once. Nothing in attn itself was wrong.

Linux refuses to run a program while any process has it open for writing. When attn stores a new build of the terminal host, it blocks every process start until the file is closed, because a process being started briefly holds a copy of every open file. The helper that tests use to write small programs, `write_program`, started its shell without waiting for that block. So the shell of one test could hold the half-written host of another test running in the same process.

The helper now starts its shell through `attn_rt::process`, the same way attn starts its own processes, and so waits its turn. The wait covers only the start of the shell, not the writing.

To force the race, four threads wrote programs in a loop while a fifth stored and ran hosts, for 15 seconds:

| | Runs refused as busy | Runs |
|---|---|---|
| Before | 1143 | 11865 |
| After | 0 | 10301 |
