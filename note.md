attnx chats can run Claude: set `attnx.anthropic_key` beside or instead of `attnx.openai_key`. A chat that moves to a model whose key is missing says which setting it needs, and goes on once it is set.

A program that attnx runs in code mode shows its code, and the calls it makes unfold from its row. Before, each call stood in the chat as if the model had made it. attnx chats stay behind an experimental setting that is off by default.

When a subagent or a program has made more calls than the chat's window holds, a call that waits for your answer keeps its card. Before, it had none.
