The Rust daemon can now run a chat with an agent program: Claude Code, Codex, OpenCode, agy, Pi and attnx. Nothing in the app uses it yet. attn's packages still carry only the Go daemon. The Rust daemon calls this code once its sessions are converted, a later step of the plan on `s-ybcemz`.

A chat waits for three sides at once: a person who types or answers, a program that writes, and the daemon that may stop at any moment. The chat's log is what makes that safe. What a person typed is a row before the program gets it, and what a program wrote is a row before anybody hears of it.

```mermaid
flowchart LR
  person([Person]) -- message, answer, stop --> chat[Chat]
  chat -- rows first --> log[(Chat log)]
  chat -- then the line --> host[Host process]
  host <--> program([Agent program])
  host -- journal --> chat
  log -- what the next daemon starts from --> chat
```

The host outlives the daemon. After a stop, the next daemon reads the log and the host's journal and goes on where the last one was.

To know that Rust does what Go does, both languages play the same sessions. A small daemon exists once in Go and once in Rust, with a stand-in for the agent program. A play gives it messages, answers, model changes and clock steps, kills it at chosen points, and notes each row, report, timer and line to the program. Go printed the values, and Rust must give the same. There are 158 plays: recorded chats, hand-written scenes, chats that move from one program to another, daemons that die or stop before and after each write, and 12 sessions that chance made up.

One fault came out of this that people would have met: a daemon that stopped while a program was starting marked the waiting message as not sent. Now the message waits for the next daemon, as in Go.

A few answers differ from Go's on purpose, mostly in how unreadable JSON is worded. `rust/attn-chats/LEFT_OUT.md` lists each.
