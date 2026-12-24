# The Rust session monitor checks a delivery again after each wait

Agents get their mail as text that attn types into their terminal. The Rust monitor that will do this waits in places where the Go one holds a lock, and an independent review found that the world could change during such a wait without the monitor looking again. Nothing shipped runs this code yet; the Rust daemon will.

- **Two messages no longer merge.** If an agent's input was reset while a message was pasted and its Enter still to come, the next message was pasted straight after it. It now waits for that Enter.
- **A message for a run that ended is not handed to the next run.** With two terminals open, attn asks which one is live before it delivers. A run that ends, a question the agent asks, or a harness that restarts during that wait now stops the delivery.
- **Changing the machine's clock no longer confuses "the user is typing".** That time is measured on a clock nobody can set, as Go does. Setting the clock back used to hold messages for as long as it was moved.
- **A classification that is given up no longer blocks that turn** from being classified again.

Conversation proposals also read the session after asking which terminal is live, not before.
