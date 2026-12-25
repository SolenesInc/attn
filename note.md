The plays of the chats, which run them against a stand-in for each agent program, now pass on a Mac too. Only test code changes.

- The test daemon wrote to a socket that did not block, and a long line was cut off when the buffer was full. A Mac's buffer is small, so 25 plays ended there.
- The machine's name and the platform are masked before anything else, as the name of a Mac runner holds what looks like a UUID.
- The driver waits until the daemon has handled the end of a program. A chat's rows go a moment before the chat does, in Go too, and a launch in that moment is refused.
- A switch that is told of twice in one step counts once. The person's order and the end of the program can both tell of it, in Go too (2 of 96 runs).
