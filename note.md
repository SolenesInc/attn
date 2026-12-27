Main has two failures since e6f48d3b77, Attnx's connections. Both are expectations that landing left behind; the product does what it should.

- **`make lint-harness`**: harnesslint began to read `rust/` (8ffa9d7f7c) while that landing was in its gate, and it refuses the word "opencode" in `rust/attn-chats/src/attnx/keys.rs`. There it is a provider of models that Attnx pays with a key, beside "openai" and "anthropic", and not the OpenCode agent. One line in `scripts/harnesslint/allow.txt` says so, for that file only.
- **`secrets_go_to_the_keychain_of_a_machine_that_has_one`**: a home that forgets its secrets now deletes `attnx.opencode_key` from the keychain too, as it must. The test listed the other three. It failed alone before the change and passes with it.
