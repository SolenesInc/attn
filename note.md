# The real-Claude Esc test waits for attn, not for a word on the screen

A test presses Esc while real Claude works, and checks that the turn ends
without a judgment. It failed on every run since Claude 2.1.358, which draws the
word "Interrupted" in two pieces. The test looked for the whole word in the raw
terminal bytes.

The test now waits until attn itself shows the session as idle because its turn
was aborted. That is what a user relies on. attn learns it from Claude's
transcript, which it reads every half second. A stack test holds that timer
still, so the test runs it. This is also why a session in such a test seemed to
keep working after Esc: only the test's clock did that, not attn.

It passes 11 of 11 with real Claude, and failed 10 of 10 while the timer stood
still. Nothing in attn itself changes.
