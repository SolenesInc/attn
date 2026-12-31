# A test of old phones no longer depends on when a shell reports its prompt

One of the tests that replay what an older phone app says failed now and then on main. attn itself did nothing wrong.

The test starts a shell and waits for one message that holds everything on the desktop, including that the shell stands at its prompt. attn learns that from a check that runs once a second. When the replay was faster than the first check, the same facts came in two messages, and the test waited for the single one until it gave up.

The replay now starts once the shell has reported its prompt. The recording of the older phone is unchanged.
