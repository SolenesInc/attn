# Read stored rows in the Rust store as Go scans them

Fixes findings 2, 3, 5 and 6 of the review `s-k1ty7a`, and one more of the same kind. Only the Rust daemon uses this code, and no app or release has it.

| Stored row | Before | Now |
|---|---|---|
| A tile, desktop or profile whose title is not UTF-8 | The whole profile failed to load | It loads, with U+FFFD for the bad byte |
| A document that one of two Go migrations stored as bytes | `Invalid column type Blob`, for the whole list | It reads |
| One bad row in a list of files, pull requests, worktrees or repositories | The list came back empty | Only that row is left out, as in Go |
| A reset of Home whose last step fails | The tiles were reset and the order was not | Nothing changes |
| A closed session that is added, given a harness or succeeded | An error without its kind | `Kind::SessionClosed` |

Go printed the expected answers of the new scenes. On the code before this change the new tests fail. The comparer sent 30,000 random calls to both stores and found no unexplained difference; it compares one announcement per reset of Home, where Go makes four. LEFT_OUT.md says so.

An independent reader went through every row loop of internal/store and found no wrong one. The raw reads they found in attn-rt are converted too.
