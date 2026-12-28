# Attnx: a key you save under an ended ChatGPT sign-in no longer looks lost

Behind the experimental setting **Attnx chats**. Fixes a bug that the review of main found (73a8c11).

When your ChatGPT sign-in had ended and you saved a valid OpenAI key, the picker went to "Choose a model." with no models, and did not say that the key was accepted. The key pays only after you sign out, so no model could answer yet.

Now the pane stays open, says that the key was accepted, and offers **Sign out and use the key…**. After the sign-out the models show, and your message still waits in the composer.

![The pane after the key is saved](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ed353e97ee2229ab091831042259e576b10d395f4e73d2bee7bf12e5a5835729.png)

A key check says that the key is good, not who pays. So the picker now waits for the next read of the account before it goes on. That also covers a sign-in that ends while the key is being checked, and a read that fails.
