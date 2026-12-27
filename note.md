# Landings from a Mac no longer fail when bash crashes

A landing from a Mac could stop although nothing was wrong with the change. The test of the landing scripts, `scripts/land_test.sh`, failed in about one of three runs there. All it said was that a log file did not exist.

The test writes small stand-in programs. One of them had no `#!` line. The system does not start such a file, so Homebrew's bash runs it itself, in a copy of its own process. That copy asks macOS for the user's languages, which macOS does not support in a copied process, and some of the copies crash. The crash was in bash, not in anything that attn does.

The stand-in now has a `#!` line, so the system starts it as a new process. It changes only this test.

| On the Mac, run in turn | Failed |
|---|---|
| `scripts/land_test.sh` before | 4 of 12 |
| `scripts/land_test.sh` now | 0 of 12 |

Your own scripts can still meet the crash under Homebrew's bash when `LANG` is not set and the Mac's region is not the usual one for its language. The bug is known to the bash and gettext projects and has no released fix.
