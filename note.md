# Attnx: connect a provider where you pick the model, and see who pays

This is behind the experimental setting **Attnx chats**. Attnx is attn's own coding agent.

Until now you had to know which setting holds which key before Attnx could answer. Now you write your first message and press Enter. attn keeps your words, opens the model picker, and the picker shows the three providers: OpenAI (your ChatGPT plan or a key), Anthropic and OpenCode. After you connect one and pick a model, your words are still in the composer. Only your next Enter sends them.

In this recording a wrong key is refused first and never saved. The right key then shows its two ways to pay, the Go plan and the balance:

![A first message with OpenCode, by keyboard alone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a9cd3e82f88fccb059a705f2189472c471846036ba8ddbe31450232ca8fa58a6.mp4)

The same on another machine, with a ChatGPT sign-in that belongs to that machine alone:

![A first message with a ChatGPT plan on an outpost](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c8563a220dc20d892ad555c4869c8495fd232527a4cbd9ebd0aa8522c3e170b6.mp4)

**Ctrl+E** (**⌘E** on a Mac) opens the connection of a provider. Here a key with a Go plan is replaced by one without. The chat keeps its model and says that it is not on this key. Removing a key names the machines and starts on **Keep it**:

![Replace and remove a key](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5e2ad4b230d6d3fedbecc84546443ebacc97c8e75fbbf45178fef0867995362f.mp4)

## Who pays

The daemon says who pays, and the app only shows it. The button under the composer names the payer, and the picker shows prices only where a key or the balance pays.

```mermaid
flowchart LR
    S["ChatGPT sign-in<br/>one per machine"] --> D
    K["Keys<br/>saved at home, for every machine"] --> D
    D["attn's daemon<br/>who pays for which models"] --> P["Picker"]
    D --> B["Button under the composer"]
    D --> C["Settings → Chat → Providers"]
```

A ChatGPT sign-in always goes before an OpenAI key. When the sign-in ends, the key stays unused until you sign out, so nothing changes to paid answers behind your back.

## What else changed

- When the daemon refuses a message, the messages that waited behind it come back to the composer too, in the order you wrote them, with their pictures and files. This holds for every agent.
- A lost connection no longer empties the picker. It keeps the last list and reads it again when the daemon is back.
- After you pick a model, attn offers **Start new chats on it too**. Nothing becomes the default without that press.
- "Sign in" on an agent is now "Connect".

The cards under a failed run do not name the provider yet. That comes after the common view for failed chats.
