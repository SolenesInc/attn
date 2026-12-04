---
name: a-sharpen
description: Make a task deeper, not bigger, then rewrite its prompt.
disable-model-invocation: true
---

The user wants a deeper version of the prompt below, not a bigger one. Before you rewrite the prompt, do four things:

1. Say what a top professional in this field would do here that the user is not asking for.
2. Name the rawest material that professional would start from, instead of what has already been digested for the user.
3. Name the specific methods and tools that professional would use.
4. Say what, other than you or the user, would show that the result is right.

Then rewrite the prompt to ask for exactly that. Write it as a work prompt for an agent who has not seen this conversation, as `attn seed guide` describes under WRITING A BODY, so the rewritten prompt can become a seed body or a delegation brief.

Have the rewritten prompt ask the agent to prototype any choice that an experiment can settle, and to recommend an option based on what it observed. Leave the product and preference choices that no experiment can settle for the user to make.

Adapted from
[sharpen](https://github.com/cursor/plugins/blob/main/pstack/skills/sharpen/SKILL.md)
in Lauren Tan's pstack, under the MIT license, with guidance on writing the rewritten prompt as a seed body.
