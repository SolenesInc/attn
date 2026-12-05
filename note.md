Two small follow-ups on s-0g1sfa from its tender.

Charge by CPU (sheriff's finding n-styzak on s-5md4vr): a frame's update charge now splits by the thread CPU time each tile's script used, counted around every entry (render, frame, changed, poll, UI handlers, list rows), the same clock the watchdog uses. Receipt under 44 busy threads on 22 cores, the over-account test with its old 20 ms heavy turn: the light tile paid over half a heavy frame's charge in 1 of 1,801 frames, against 6 of 1,803 with the wall-clock split; failures 1/30 against 4/30. The remaining case is the test's synthetic charge landing in a window where the heavy tile ran nothing, not preemption.

attn view read printed "problem: line 0: ..." for a script problem the app reports without a line, such as attn stopping the tile. The CLI now leaves the line out when there is none. New stack test reproduces it (failed before the fix with that exact line).
