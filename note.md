Claude models now have one name everywhere in attn: the exact version, such as Opus 5.6 (`claude-opus-5-6`). A chat no longer opens as "Opus 5.6" and turns into `claude-opus-5-6` after the first message.

Claude Code lists its newest models under short names such as `opus`, and reports the version once it runs. attn kept both. The two did not match on screen, and a saved `opus` could move to a newer model without anyone choosing it.

```mermaid
flowchart LR
  CLI["Claude Code lists opus, which runs claude-opus-5-6"] --> A["attn's Claude adapter"]
  A -->|"claude-opus-5-6"| P["Model pickers and settings"]
  A -->|"claude-opus-5-6"| C["Chats"]
  S["Saved opus: roles, crew, settings, automations"] -->|"converted once"| V["claude-opus-5-6"]
```

A new chat on a real Claude Code, before its first message:

![A new chat names Sonnet 5.6 under the composer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bdfcdae19733a0036a029598047fe1e84e034527088f31748f0e1145d2f1aedb.png)

The same chat after two replies, then a switch to Opus and one more reply. Claude's own transcript says that `claude-opus-5-6` wrote the last one:

![The chat names Opus 5.6 after the switch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/48eb0a88f1e433482f9d6ba50156aa60a376d31cdc1f55b17986ef0ca181a090.png)

Saved choices for Claude, including the automations that are switched on, keep the model they ran on the day of the update. `opus` became `claude-opus-5-6`, `fable` became `claude-fable-5-2`, `sonnet` became `claude-sonnet-5-6` and `haiku` became `claude-haiku-5-5`. When a newer version ships, you choose it.

Typing `--model opus` for a terminal still works for now. The next landing of this plan refuses it and lists the exact names. Plugins can still send `family`; attn reads it as `tier_name`, the name that sorts a model into light, standard or deep.
