Three daemon tests that turned `main` red pass again. Nothing in attn itself changes.

Since the last Garden landing, attn refuses to close an agent at its own request
while a seed it works on is still growing and has no wait. The tests still had
agents that did that. Two automation runs now finish their seed before they close
themselves, as a real agent has to. In the third test the user closes the agent,
which is still allowed.

One of the tests now also covers what happens to an automation that keeps one
agent. When a run finishes the seed and closes, the next run opens the same seed
again and resumes the same conversation.
