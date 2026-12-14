Settings → Models now lists a harness's chat adapter's models under "<name> in a chat", beside its terminal's, while `chat_agents_enabled` is on. A tier picked there applies to chats on that harness alone.

`model_tier_overrides` entries gain an optional `"kind":"chat"`. An entry with no kind stays the terminal adapter's, exactly as released overrides are stored, so nothing migrates. A kindless override no longer reaches a chat whose adapter lists the same model id; before this change, a Codex terminal tier on `gpt-6-luna` also retiered Codex chats.

`chat_providers` answers now carry the harness's one account as `provider`, not a `providers` list.

![Settings → Models with chats on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d1ae07732cf17aa11a74ae6309490f796d499b14fb1895bef3c41b4afe180ba4.png)
