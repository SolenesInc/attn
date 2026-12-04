---
name: a-reframe
description: Learn the expert words for what you are building, then rewrite its description with them.
disable-model-invocation: true
---

Teach the user the expert words for what they are building, as the request below describes it. Start from the user's own files, code and description, not from a summary of them.

If the description could name more than one problem, first list the 2 or 3 problems it could be. Give each problem the one term that names it and the sign that tells it apart from the others. Then teach the words for the most likely problem, and say why you picked it.

1. Give 8 to 12 terms, ranked by how much each term would change what gets built. For each term, give:
   - The word, and its meaning in one plain sentence.
   - The part of the user's description it names.
   - One real project, paper or system that uses the word that way, with a link.
   - What the word lets the user ask an agent for.
2. Pick 2 or 3 neighboring fields that solved the same shape of problem under other names. For each field, say what carries over, where the analogy breaks, and which terms come back.
3. Name what the user did not mention but should care about.
4. Rewrite the user's description with the new words.

Open every link and confirm that it uses the term that way. Cut any citation you cannot confirm. Do not pad.

Adapted from
[reframe](https://github.com/cursor/plugins/blob/main/pstack/skills/reframe/SKILL.md)
in Lauren Tan's pstack, under the MIT license.
