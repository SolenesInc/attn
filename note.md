# An agent gets its opening prompt back when its terminal host dies

When the process that holds attn's terminals dies, attn starts each agent again. An agent that had not begun its first turn came back idle, without the task it was started with, and attn had forgotten that task too. Now the agent comes back with its opening prompt.

attn holds an agent's opening prompt until the agent reports that it is working on it. A reload already gave the held prompt to the new run. The start after a lost terminal host did not: it used the stored launch, which has no prompt, and the new run then replaced the held prompt with nothing.

For example, you start an agent with "Investigate the retry queue", and its terminal host is killed while the agent is still loading:

| | Before | Now |
| --- | --- | --- |
| The agent comes back | with an empty prompt | with "Investigate the retry queue" |
| A later reload | has no prompt to give | still has it, until the agent begins |

An agent that already began its first turn comes back as before: it resumes its conversation, and the prompt is not sent twice. attn keeps the held prompt in memory only, so a restart of attn itself before the first turn still loses it.
