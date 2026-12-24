# A cron job that keeps crashing the Rust daemon is left off

In the Rust daemon a panic in a job stops the process. An ordinary job is given up on after 5 of them, but a cron job never was, so one bad cron job would have stopped the daemon on every start. Nothing that ships runs this code yet.

```mermaid
flowchart LR
  run[cron kind runs] -->|good| zero[count 0]
  run -->|ordinary failure| same[count unchanged]
  run -->|panic stops the daemon| next[next start: count + 1]
  next -->|below 5| run
  next -->|5| off[left off: log and errors say why, all other jobs run]
  off -->|another build starts| zero
```
