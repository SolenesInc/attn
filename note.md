Two tests of the daemon's log no longer fail when the machine is busy.

The daemon hands its log lines to a thread that writes the file, so that a slow disk holds nothing up. Stopping the daemon ends it at once, and lines that the thread has not written yet are lost. That is how attn is meant to stop. The tests started the daemon, stopped it at once, and then expected the line `WebSocket client connected` in the file.

```mermaid
sequenceDiagram
  participant T as Test
  participant D as Daemon
  participant L as Log thread
  T->>D: connect
  D->>L: "WebSocket client connected"
  T->>D: stop
  Note over L: the process ends before the write
  T->>T: reads daemon.log, line missing
```

The tests now wait until the line is in the file and stop the daemon after that. They still check the same things: the file stays under 20 MiB, keeps its newest lines, goes on after a start, and tells the local time.

One of them failed on `main` in run 52049864052. I made the failure certain with a temporary build that delays this one write by 200 ms: each test failed 5 of 5 times. With the change, both pass 5 of 5 on the same build.
