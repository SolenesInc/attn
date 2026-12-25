The daemon that is being rewritten in Rust now prepares and protects itself the way the shipped Go daemon does. When it starts it copies its database, and copies it again every six hours, keeping the newest twelve copies. It asks your login shell for your environment, so a terminal it opens has the same `PATH` as one you open yourself. If the shell does not answer in time, a notification says so, and the notification goes away once a later attempt succeeds. The Rust daemon is still not in the app or in any release, and it still refuses a real attn folder.

It also writes down each run in a small file next to its lock: an id, its process and when it began. At the next start it reads that file and works out how the previous run ended: it was stopped on purpose, the machine restarted, or it went away without a word.

```mermaid
flowchart TD
  Lock[Take the lock] --> Open[Open the databases]
  Open --> Env[Ask the login shell for its environment]
  Env --> Run[Record this run, judge the last one]
  Run --> Serve[Serve the app]
  Serve --> Recover[Find the terminals that kept running]
  Recover --> Copy[Copy the database]
  Copy -->|every 6 hours| Copy
  Env -. a new terminal waits for this .-> Terminal[Open a terminal]
```

Only a new terminal waits for the login shell. Everything else starts at once, so a slow shell profile delays the first terminal and not the app.

Three faults of the Rust daemon that earlier landings left are gone. It opened the database in its data folder even when the configuration named another one. A client that left while it was still introducing itself could stay in the list of connected clients. And a message over the size limit was read in full before it was refused; its size is now checked first.

The tests can now move the Rust daemon's clock backwards before it starts, which the backup tests need: they begin in the year 2000 and step forward through a year of copies. Eleven more tests written for the Go daemon now also run against the Rust one.
