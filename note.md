attnx chats can now run on a ChatGPT plan.

- **What you see:** Settings → Chat has a Sign in button for attnx, like the other chat harnesses. It opens a terminal with `attnx sign-in`, and the browser does the rest. While you are signed in, OpenAI's models answer on your plan, with the models of your account, and never on an API key. When OpenAI ends the sign-in, the chat says so and offers the next one.
- **Who keeps what:** the attnx program keeps the sign-in and renews it. attn never reads it. An API key stays in attn's settings, as before.
- **Found while trying it in the app:** a sign-in that starts from a row that is ready on an API key had its terminal closed at once, and the row did not follow a key that was set or removed. Both are fixed for every harness.

Checked with the release build of attnx (SolenesInc/attnx dbaeb7b) against a scripted ChatGPT, from the sign-in to the sign-out, in the app and over the wire. No real account was used.

![s5](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dc03cbaaf9fc43ad6a00fe16799b0ce3b700d3f70fa761c7742808d5f495261c.png)

![s8](https://land-feed.caketroll.cloud/m/SolenesInc/attn/00455272fd85109e95f958203de6f039c18438ce869c0d1f99bb878dcecf4d30.png)
