# The account plays pass on a loaded Mac

A landing from a Mac could fail in `attn-chats --test plays`, at the step that installs a chat program, although nothing was wrong.

macOS checks each new file before its first start, one at a time, about five in a second. While a gate starts its tests, new files wait in line. The play gives up after 20 s, and the program that attn has just unpacked is a new file in every run.

```mermaid
sequenceDiagram
  participant play
  participant attn
  participant macOS
  play->>attn: install
  attn->>attn: unpack the program
  attn->>play: about to start a program
  play->>macOS: start it once, wait for its end
  macOS-->>play: checked
  play->>attn: go on
  attn->>macOS: start it, no wait
```

The same 12 tests, while 120 other new programs waited (26 s in line, median):

| | run 1 | run 2 |
|---|---|---|
| before | 8 fail | 8 fail |
| now | all pass | all pass |

Only test code changes. No limit is raised, nothing is retried, and no recorded answer changed.
