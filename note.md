The nightly SDK parity check no longer fails at random on the scenario where a caller refuses two file reads in reverse order.

The check runs each scenario against Claude Code twice, once with Anthropic's TypeScript SDK and once with attn's port of it, and compares the two. In this scenario Claude Code waits on two permission requests, and the caller answers the second one first. The caller sent the two answers back to back, and Claude Code writes its two refusals in a different order depending on whether it reads both answers at once:

| How Claude Code reads the answers | What it writes |
| --- | --- |
| both in one read | running, running, refusal 1, refusal 2 |
| in two reads | refusal 2, running, refusal 1 |

Anthropic's SDK runs into this too, but attn's test driver leaves a longer gap between the answers, so it hit the second case far more often. The port itself was right.

The caller now waits until it has seen the second refusal before it answers the first request. Claude Code therefore always reads the answers apart, and the scenario still shows answers arriving in reverse order, each matched to its own request.

Runs on Claude Code 2.1.349, two at a time, that wrote refusal 2 first with the old scenario or in any order but the expected one with the new:

| | attn's port | TypeScript SDK |
| --- | --- | --- |
| Before | 25 of 150 | 1 of 150 |
| After | 0 of 150 | 0 of 150 |

The comparison rules and the port are unchanged, so a real reordering still fails the check.
