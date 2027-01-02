The nightly replay of the Claude SDK corpus no longer fails at random on three error-result scenarios.

These scenarios play a scripted stand-in for `claude` that reports a failed turn, writes a few more frames and exits 1. Anthropic's SDK closes the CLI's stdin as soon as it reads the first result, and attn's port does the same. The scripts did not wait for that close, so it raced the exit: on a busy machine the stand-in sometimes logged the close, which the recording did not have.

The scripts now wait for stdin to close before they write the remaining frames. The recordings were made again with the real SDK 0.3.356 and show the close in the same place. The port and the comparison did not change.
