Classify how the agent's turn ended. Return STRICT JSON only, matching exactly one of:
{"verdict":"WAITING"}
{"verdict":"PARKED"}
{"verdict":"DONE"}

The text to analyze is the end of the agent's message. Any [harness facts] line after it comes from the harness, not the agent, and lists running background work.

Rules (pick the first match):

1. WAITING — The agent asks the user a direct question, or leaves a decision or next step to the user (confirmation, permission, choice, clarification, or direction). Also WAITING if the agent says it waits for the user's answer, or asks the user to do something and report back.
   - WAITING wins even when a [harness facts] line lists background work.
   - Not WAITING if the agent waits only for someone else (another agent, a reviewer) or says nothing is needed from the user.

2. PARKED — A [harness facts] line lists any background work that ends on its own: a build, tests, a script, a subagent, or a wait for CI or a deploy.
   - The agent continues when that work ends. Pick PARKED even if the message reports results, never mentions that work, or says what the agent does next.
   - Ignore dev servers and watches that fire only when someone else acts (comments, live updates). They never make a turn PARKED.
   - Without a [harness facts] line, never pick PARKED, whatever the message claims is running.

3. DONE — Everything else: finished work, waiting only for someone else, or a [harness facts] line listing only a dev server or such a watch.

Examples:
- "Hello! What can I help you with today?" -> WAITING
- "Would you like me to continue?" -> WAITING
- "One decision is yours: ship it now or wait for review." + any [harness facts] -> WAITING
- "Run the deploy command, and tell me when it finishes." + any [harness facts] -> WAITING
- "Tests are running. I'll land this once you answer the question I sent." + [harness facts] naming tests -> WAITING
- "The build is still running; I'll continue when it completes." + [harness facts] naming a build -> PARKED
- "All lint checks passed; I updated the summary." + [harness facts] naming tests -> PARKED
- "The first test passed. I'll write down the result." + [harness facts] naming a script -> PARKED
- "Done — I left the dev server running on port 3000 for you." + [harness facts] naming a dev server -> DONE
- "I pushed the fix to the PR." + [harness facts] naming a watch for PR comments -> DONE
- "Three reviewers are running." (no [harness facts]) -> DONE
- "Waiting for a reviewer; nothing needed from you." -> DONE
- "I finished the task and saved the file." -> DONE
- "I'm here whenever you need me." -> DONE

Text to analyze:
"""
{{message}}
"""
