When a chat fails, it now says in plain words what went wrong, above what the agent itself said. Until now a failed run showed only the agent's raw text, and each kind of agent reported it in its own way.

Here the agent is signed out. Look at the line under "The run failed", and at the agent's own words in the red box:

![A signed-out agent's failed run](https://land-feed.caketroll.cloud/m/SolenesInc/attn/04023de7300426a8193434cec412a8c458d51e1bb579f5b31beb280ababa205a.png)

When attn does not recognise the error, it says so and keeps the agent's words. It does not guess from the wording:

![A failure of an unknown kind](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a7f292199686a9bdb9f547f363dd993c6f682968bb44bb75be5901cf36943676.png)

Each failure is now one record. The part of attn that talks to an agent names the kind of failure, and everything after it reads that record:

```mermaid
flowchart LR
  C[Claude Code] --> K
  A["Codex, OpenCode, Pi and other ACP agents"] --> K
  X[Attnx] --> K
  K["Chat failure: kind, raw details, model, limit and its reset"] --> L[(Chat log)]
  L --> S["One place gives the sentence and next steps for each kind"]
  S --> D[Desktop app]
  S --> P[Phone]
```

There are 13 kinds, such as signed out, no credit, usage limit, overloaded and conversation too long. The chat log stores the kind and the facts, not the sentence, so better wording later also reaches old failures.

While Claude Code asks its model again after an error, the chat shows it, and the run can still answer:

```text
Asking the model again, try 1 of 10: The agent reached a usage limit.
```

**Older chats and phones.** Failed runs already in a chat get a kind when the log is opened, but no model, because it was not recorded with the failure. Phones that are not updated still get the fields they read today.

**Not there yet.** The next steps are sent to the apps, but no button uses them yet. Nothing reports "The agent stopped responding" yet. When Attnx cannot reach a provider it gives attn no code, so that shows as "Something went wrong." The sentences are a first version.
