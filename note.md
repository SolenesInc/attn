Two fixes to what attn's own chat entries brought with 37e2447e27.

A chat screen that opened while a run of yours was at work went blank when another agent's message was steered into that run. It keeps showing the run now, with attn's line in it.

After a restart, an answer to you opened no turn when a run that attn's input started followed it at once and ended with `NO_REPLY`. The chat now reads where its last run ended when it loads, so the answer opens its turn.
