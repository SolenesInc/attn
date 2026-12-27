# Gate clones on a Mac keep at most 25 GB per target folder

The landing gate builds Rust in folders that a machine keeps, and it cleans a folder only when it is over a limit. The limit was 64 GB everywhere, so on a Mac nothing was cleaned before the disk was short. It is now 25 GB on a Mac and stays 64 GB on Linux.

A folder over the limit first loses the compiler state that no build uses any more. Only when that is not enough is the whole folder deleted, and then one gate compiles everything again.

## Why 25

The folder for the tests, on Victor's Mac after the first gate that built the split daemon:

| Part | GB |
|---|---|
| Whole folder | 32.3 |
| Superseded compiler state, deleted first | 8.0 |
| What stays after that | 24.3 |
| What one gate needs, about | 11 |

So the next gate deletes 8 GB and keeps the rest. The 13 GB between the last two rows is mostly output of older crates, such as the daemon before its split. The gate cannot tell it from current output, so it goes only with the whole folder. That happens soon after this lands, and the folder then has 14 GB of room.

The folder for clippy holds 19.2 GB, and the two for the app hold 6.7 and 1.5 GB, so the limit does not touch them now.

## Checked

`scripts/in-gate-clone_test.sh` passes on the Mac. It shows that a folder over its limit loses superseded state first, and everything only when that is not enough. The limit reads 25 on the Mac, and 64 when `uname` says Linux.
