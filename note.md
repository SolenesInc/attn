# Catch fast runs: no working frame while a verdict is pending

Fix for 56c5315fb, behind the experimental `state_replay_enabled`, which is off by default. A fast Claude run that stopped before attn's resolver looked at it showed **working** after it had stopped, for as long as its classifier verdict was pending: the pass that found the verdict pending applied the missed working state alone.

Such a pass, and a pass that finds no resolution or an unfinished dwell, now keeps the missed run. The pass that can apply the final state replays the run together with that state in one publish. The tile goes straight from the old idle to the new idle with the turn open, as the run was meant to look.
