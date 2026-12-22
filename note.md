The nightly SDK parity matrix failed on `background/agent-restarts-after-its-command` because of a race inside the Claude CLI, not a bug in attn's Go port: the TypeScript reference varies the same way. The scenario and two like it now hold the model reply that raced, so each run has one order.

The matrix no longer says a difference is the port's when a single paired reference run matches, because a rare race usually passes one pair. The job still fails on any difference. The normalizer also masks the part lengths in `tool_result_meta`, which change when a duration gains a digit.
