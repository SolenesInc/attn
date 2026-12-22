The agent filter in the attention queue sidebar now also finds an agent by the seed it tends: type a seed's id (`s-kpaftb`) or a word of its slug. Part of the agent's name still works. attn's own sidebar and the Sessions module's sidebar behave the same.

In the module, a keystroke no longer places waiting turns and runs again, which the filter never hides, so a keystroke at 1,000 sessions runs 17% fewer instructions than before, seed lookup included.
