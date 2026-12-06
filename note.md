In the automations queue, the stop of a run you prompted now pushes to your phone, at once or after the hold. Before, every waiting push from that queue was silent unless the agent had opened its turn with `attn turn open` (bug 0df1b3a).

- The run recorder says whether the run that just stopped was prompted: it started from your prompt, or your prompt reached it while it worked. Answering an approval with Enter does not count. The view carries that as `UserStop`, and `waitingNote` lets it through beside the agent-opened-turn case.
- A held push no longer re-checks the automations-queue rule when it is released. It passed the rule when it was held, and re-checking it against in-memory state would drop a held push after a daemon restart.
- Limit: a daemon restart while a prompted run is still working forgets the prompt, so that one stop stays silent. Keeping it would need a stored turn stamp and a migration.

The new wire test beside the agent-opened-turn one covers routine stops (also after an approval you answered), a prompted stop, a prompted stop that crossed an approval, and the held path. The older automations-queue test expected user-prompted stops to be silent, and now expects them to push.
