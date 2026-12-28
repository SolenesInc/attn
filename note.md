Checking a finished build of attnd now takes under a second instead of 13

After the gate builds attnd, the build store checks that the compiler read no file outside the folders that name the build. If it did, the stored program could hold old code, so the store refuses it. That check compared each of 2,891 files with 61 folders in a Bash loop. It now runs as one awk program.

| Over the same finished debug attnd, on oma at a load of 21 | Before | After |
| --- | --- | --- |
| Seconds for the check | 13.0 | 0.6 to 1.0 |

It refuses the same files with the same message: with most of the folders taken off the list, both versions print the same 2,146 lines.
