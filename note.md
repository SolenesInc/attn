The Agent SDK port is checked against Claude's real API with eight short scenarios. One of them, `turns/thinking-one-number`, failed now and then although the port was fine: it asked for 17 times 3, the model usually answered without thinking, and sometimes it spent its one turn on a tool call.

It now asks a counting question that takes thinking. In 240 real runs every one thought and none called a tool. What the check compares is unchanged.

When a real-API run is stopped early, the report now keeps the recording of it, with tokens masked, so the cause is visible without another run.
