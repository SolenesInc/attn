The user rejected reaching a signed-out provider's sign-in card by typing a made-up model id into the chat's model picker (C48 run 2). A signed-out provider has no models, so the picker could not offer it at all. Orchestrator and user default: option A.

- The chat's model picker lists each provider of the chat's harness and machine that has no account yet, under its models: "Sign in to <name>", or "Download <name>" when attn can install it, matched by the filter. Choosing one by click, arrows and Return, or Return in the filter when no model matches, shows that provider's card in the chat's dock and presses its main button.
- Once that sign-in succeeds, the picker reopens filtered to that provider, but only while the keyboard is still in that chat and no other picker is open.
- At rest or failed, the asked card offers "Not now". Picking a model, or the provider reading ready by another route, also gives the dock back to the chat's own provider.
- Other route pickers (crew, delegation, background, agents, automations) pass `sign_in: None` and are unchanged.
- Two wire tests, each failing without its part: a keyboard-only sign-in from the picker that ends by picking the new model, and the "Not now" exit after a cancel.
