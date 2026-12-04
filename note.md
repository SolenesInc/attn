Found while the user ran C48 of s-k33f3z live. After a provider was signed in from a chat's card, the chat's model picker still listed the models from before, when a signed-out provider lists none. The person couldn't pick the model they had just signed in to.

- When attn re-reads a machine's providers after an account change (the sign-in's end, the sign-in shell's exit, a run that a sign-out ended), it now also asks that machine's models again.
- New wire test: a signed-out provider lists no models; after the sign-in from the card, the picker offers the provider's model and picking it sends `chat_model`. It fails on the old code with "no models option starts with Model A".
