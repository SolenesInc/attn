Sign in from a chat's dock by keyboard alone, end to end in the packaged app.

- A sign-in that succeeds now takes the provider as ready at once, so the card goes without waiting for the providers to be listed again, and the keyboard goes back to the chat's composer, so one Return sends the words that waited. Before, the card stayed until the listing answered and the keyboard stayed in the closed shell.
- The mock Sigma server can list providers that have no account and sign them in through a terminal (`mockSigma.mjs login`).
- New scenario `native-chat-sign-in`: with Claude signed out, the chat takes words, Return starts the sign-in, its shell takes the keys, the provider signs in there, the card goes, and Return sends. It passes on attn-linux, and `native-chat-tile` and `native-chat-talk` still pass with the mock change.

Seed: chat sign-in card (s-k33f3z), check C47.

![02-sign-in-shell](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b85fb4451d3012a0a96c33fbf129e89568fd6d469a083a11c8cbf13f58885efd.png)

![native-chat-sign-in](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0f843c1690624b5f0e2fe43d8939093ad9c39b051d33b7d077bebb5e3c9606eb.png)
