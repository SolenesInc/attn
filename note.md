When a chat goes to another harness, the agent it had before is stopped even when the launch has run out of time.

- A launch has 30 seconds. When they ended just as the new harness took the chat, attn could not stop the agent that the old one had left running, and deleted its journal although it lived. The agent then ran on with nobody to end it.
- The stop now runs on attn's own time, and the agent's folder stays unless the agent was stopped or is gone. The same holds when a start is taken back.
- Go and Rust have the fault and get the fix together, with a test each. Both tests failed before.
