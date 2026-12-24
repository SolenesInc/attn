The Rust daemon that will one day replace attn's Go daemon can now do for each agent program what the Go one does: start and resume Claude Code, Codex, OpenCode and the agents that plugins register, trust folders for them, name their sessions, follow their turns, ask them short questions and read their models.

Nothing in attn runs this yet. No app, package or release contains it, and the Go daemon does not call it. The Rust daemon calls it once its sessions and terminals are converted too.

Codex and OpenCode run one server for each profile, which all their terminals share. That is the part where most can go wrong, so one supervisor watches over both:

```mermaid
flowchart LR
  t1["terminal"] --> view1["attn's socket for it"]
  t2["terminal"] --> view2["attn's socket for it"]
  view1 --> server["the profile's Codex server"]
  view2 --> server
  attn["attn's own connection: deliveries, compactions, titles"] --> server
  sup["supervisor: starts it once, replaces it when nothing runs, stops it when nobody needs it"] -.-> server
```

To check it, Go plays recorded scenarios against stand-in servers and programs, and writes down each answer, message, start and file. Rust plays the same steps and must match. In a restart of the Codex server, for example, a terminal connects, a turn runs, attn asks for a new version, and the server is replaced only after the turn ends. Both daemons must tell the same story in the same order.

Reading the two side by side found faults that the recordings had not. Two are typical:

- A daemon that stopped while a Codex server was starting could wait 30 seconds for it. It now ends at once.
- A terminal that closed at the moment its socket opened left the socket behind, and the profile's server never stopped. It is now removed.

In two cases Rust refuses to repeat what Go does. When the user's Codex config writes `projects` on one line, Go adds a table that makes the file unreadable to Codex. Rust leaves the file alone and says why. A Claude config of `null` makes Go panic, and Rust treats it as empty. `rust/attn-adapters/LEFT_OUT.md` lists every other difference.

The recorder in Go was itself unsteady at first: it asked for the next answer before the adapter had handled the last message. It now waits for signals, and the scenarios passed 1,800 plays under load, 600 of them with the race detector.

GitHub had no Mac for this change's test run, so the Mac result follows after the landing. Linux passed everything.
