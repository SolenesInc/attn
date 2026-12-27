# An Attnx chat no longer sticks after two problems with one MCP server

attnx reports a problem for each tool of an MCP server whose name it cannot use. attn gave all problems of one server the same entry id, so the chat's log refused the second one. The chat then tried the same batch every second for good, and no later message reached the agent.

- Each problem now has its own entry and shows once in the chat.
- In the chats of every harness: when the log refuses the same batch twice at the same position, attn stops that agent, says in the chat what it could not keep, and goes on as after any agent that ends by itself. An Attnx run goes on in a new process. A Claude Code or OpenCode run ends as cut short, and the next message starts a new agent.

## Checked

- Two new wire tests fail without their repair and pass with it, also 10 times each with the race detector.
- The recorded plays lost-2 and plain-2 held the stuck chat as right. They and the five others that name a problem are recorded again.
- The same refusal, forced by hand in a Claude Code and an OpenCode play, showed the notice, and the next message started a new agent.
- One independent review of all three commits found no P0 or P1.

## A flaky play, repaired on the way

The first gate failed in attnx_session_1::dies_after_a_batch_is_kept, a test race that main has too: a play that kills its daemon did not wait for the pass that keeps its agent's end. With that point held for 250 ms, 4 of the 56 plays that kill or stop their daemon fail on main, and none with the repair.

Other errors that repeat, such as a journal line that attn cannot read, are still tried again every second with only a line in daemon.log.

Seed: s-0ke0pb
