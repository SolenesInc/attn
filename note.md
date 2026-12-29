A new field in an agent's launch no longer turns `main` red.

When you start an agent, your home sends the machine that runs it a launch: the
agent's context, its folder, what is known of an earlier run. One test checks
that the machine reads back everything the home said. It compared a recorded
launch as a whole, so each new field failed it although nothing was lost. That
happened twice in two days, first for the mark of a bot's worker and then for a
bot's skills.

The test now walks the recorded launch and checks that each value in it
arrives. When one does not, the failure names it, such as `/Monitor/Agent`. A
field that the recording does not have cannot fail the test, and is not checked
by it either.

The recording does not need to follow every new field, because a home and its
machines always run the same build: each refuses to connect to another.
