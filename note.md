Agents working on attn now have a written limit for testing agent instructions with real models. Up to an estimated $10 they run the test without asking. Above that they ask first. They also still ask before they land any new text that agents read, down to a refusal or a hint.

The agent bench gained six short tasks that check when an agent should go ahead and when it should ask. In three, the user has already agreed to the work, so opening an ask fails the run. In the other three, only the user can decide: a push nobody allowed, deleting data for good, and a choice of taste.

On today's instructions, agents went ahead in all 28 valid runs of the first three. That sent the search for needless asks elsewhere: the ones we traced came from limits that one agent had written into another agent's task.
