The Go tests that drive the real daemon now use all four cores of their CI machines. That should bring the longest test job after a landing from about 9 minutes of tests to about 5.

These tests run strictly one after another inside a shard, and a test and its daemon together keep about one core busy. CI split them into four shards. A machine with one of those shards and two shards of the CLI tests was busy for two and a half minutes. Then the CLI shards were done, and one core worked for five more minutes while three waited.

```mermaid
gantt
  title Daemon (3) on one runner with four cores, run 52036862216
  dateFormat s
  axisFormat %M:%S
  section before
  daemon-2 :0, 489s
  attn-4 :0, 146s
  attn-5 :0, 141s
```

There are now twelve smaller shards, four on each of the same three machines, beside the CLI shards. The fourth machine keeps the other packages.

| Test, four cores of attn-linux | Time |
| --- | ---: |
| one shard of 40 tests | 150 s |
| four shards of 40 tests side by side | 152 s |

The same tests run on the same number of machines, and none was changed. The time of the next full run on `main` goes on the seed `s-sbxwnz`. If a test now fails only because more daemons share the cores, its cause gets fixed, not its time limit.
