Two tests of a chat that attn gives up no longer fail now and then. Nothing changes in attn itself.

The tests play a chat whose daemon dies five times in a row in the middle of a step, after which attn ends the run as failed. The stand-in agent in the test had not yet heard the first message when the first daemon was killed. It answered only once the run had been given up, and by then attn had often ended it, so the answer had nowhere to go.

The stand-in agent now hears and answers the message right after the first kill, while no daemon runs. That also means the kill cannot cut off a step, which would count as one more death.

The count of deaths was checked as well: in 400 plays, attn never gave a run up before the fifth daemon died.
