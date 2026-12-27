# A missing program is refused also when files are handed to it

- A start could be reported as done although the program is missing: the files for it were put at the numbers from 3 on, and could overwrite the pipe on which the standard library reports a failed start. It happened in 122 of 300 starts beside a thread that opens and closes files, and once on main (run 52034759136). A file now keeps the number it has and the program is told that number, so nothing is overwritten. Only `daemon ensure` hands files over.
- `scripts/ci-main-red.sh` read a push run of ci-macos.yml from before those runs were stopped as the newest one, and named it red for good. It now reads all runs of that workflow as one track.

Run by name: the two test files of attn-rt on Linux and on a Mac, two tests of `daemon ensure` on Linux, ci-main-red_test.sh. One reader found no P0 or P1 fault. Its remark that the harness's own descriptors reached the daemon too is repaired after that run, and compiled only.
