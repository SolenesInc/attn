The test suite's stand-in for a chat agent no longer throws away a stop that arrives just as its run begins. Nothing changes in attn itself.

Many of attn's chat tests talk to a scripted agent instead of a real one. When it read a prompt, the scripted agent first told the test "I have the prompt" and then started working on it. Its first act was to discard any stop left over from an earlier run. If the machine was busy and the work started late, the test had already sent a stop for this run, and that stop was discarded too. The run then waited forever and the test gave up after a minute, which is the failure most likely seen on `main` in the test that stops a chat and continues it.

The scripted agent now discards leftovers before it tells the test about the prompt. It reads one message at a time, so at that point only a stop from before this prompt can be waiting.

The failure never reproduced without help. With a 300 ms pause added where the work starts, the test failed 3 of 3 times before this change and passed 10 of 10 after it. The pause is not part of the landing.
