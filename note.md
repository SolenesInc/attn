A test on main failed once and looked as if attn had lost an agent's last reply when its chat closed. No reply was lost. Only the test changes here.

With conversation search on, attn reads a chat's log one last time when the chat closes. It waits for the agent's process to end first, because the agent may still be writing. The test looked for the reply as soon as attn itself was at rest. On a busy machine the process could still be ending then. The test now waits until attn has handled the end of the agent.
