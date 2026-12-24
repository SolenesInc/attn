# The Rust git code gives the right error on macOS 15

The Rust tests are green on GitHub's Macs again. No app or package changes, because the Rust daemon is in none of them.

When git is started in a folder that is really a file, attn should say "not a directory". Go enters the folder itself and sees that. macOS 15 answers "no such file or directory" for the same start, and the Rust passed that on. Linux and macOS 26 give the right words, so neither the landing gate nor a newer Mac showed it.

The Rust now asks the folder for the reason, on every system. The recorded answers also hold a folder that is closed to the user.

Checked on a macOS 15 runner before landing: https://github.com/SolenesInc/attn/actions/runs/51513210675
