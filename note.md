# The model attn shows is the model that runs

Every new session now starts on one exact model, such as `claude-sonnet-5-6`, and attn shows, records and launches that same model. It holds for a chat, a terminal, a delegation, a role, a crew member, an automation, a bot and its routines, and for a session that you reload or reopen.

Before, attn could pass no model at all, or a name such as `opus` that means another version next month. The harness then chose, sometimes from a settings file in the folder, and attn showed its own guess.

This chat started with no model chosen, in a folder whose Claude settings say `opus`. attn picked the default that Claude lists, Sonnet 5.6, and Claude's own transcript says that Sonnet 5.6 answered:

![A chat on Sonnet 5.6 in a folder set to opus](https://land-feed.caketroll.cloud/m/SolenesInc/attn/37bcd59ef43c2bbefbdf5a3e99054fd831edc1e1a39954bff046d70084472c20.png)

## How a model is picked

One function in the daemon answers for every way to start a session:

```mermaid
flowchart TD
  A[Start a session] --> B{Resumes one that ran before?}
  B -- yes --> C[Its recorded model, even if no longer listed]
  B -- no --> D{Was a model named?}
  D -- no --> E[The default in the harness's list]
  D -- yes --> F{Is it in the list?}
  F -- yes --> G[That model]
  F -- no --> H[Refused, with the models you can pick]
  C --> I[Recorded, shown and passed to the harness]
  E --> I
  G --> I
```

A model that is not listed is refused when you save it and when you start on it, and never swapped for another:

```text
$ attn delegate --brief "…" --agent claude --model opus
delegate: Claude Code offers no model "opus" in a terminal; pick one of
claude-sonnet-5-6, claude-fable-5-2, claude-opus-5-6, claude-haiku-5-5
```

Settings, roles, crew members, bots and automations refuse it the same way. The pickers save the exact model of the row you pick, the default row included. When a harness cannot list its models, attn takes the name as you typed it, because it has nothing to check it against.

## When the model changes later

If a harness goes over to another model by itself, the chat shows the new one and says so in a line. If you type `/model` in a Claude terminal, attn records the new model, and a reload keeps it. A crew member that has a saved model goes back to that one on a reload. In other terminals attn keeps showing the model it launched.

A bot's routine runs on the bot's model. Here the bot moved to Haiku 5.5, and its next routine run answered on Haiku 5.5:

![A bot's chat after its model changed to Haiku 5.5](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bbdd5544e13de2e688f8dad642682fb8c579a59ae0778a4ac931997a50e9baca.png)

## What to expect

- Claude settings in a folder no longer choose the model of a session that attn starts. Name the model in attn instead.
- Scripts that pass `--model opus` now fail with the list. Give them an exact model.
- The first Claude session after attn starts can wait about 4 seconds, while Claude lists its models.
- Chats from before this change are left as they are. One that still holds `opus` keeps it until Claude reports the exact model or you pick one.
- Background work, such as naming a session, takes the first listed model of its tier, or the harness's default when none is of that tier. attn no longer has model names built in for this.
- Roles are checked against the list on your home machine. `attn delegate roles rollback` can bring back a table with an unlisted model, and starting that role then refuses it.
- In a Claude terminal, moving between Opus and its 1M-context variant of the same version tells attn nothing, so attn keeps the earlier one.
