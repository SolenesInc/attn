A bot's own chat no longer names a model, on the phone or on the desktop, and shows nothing of the tools the bot uses. You still see its messages, the three dots while it works, the requests that need your OK, and its failures.

A bot is set up once, on its page, so its chat was the wrong place to change its model. On the desktop, everything that used to open the model picker over the chat now opens the **Profile** tab of the bot's page: the shortcuts for the model and the effort, `/model` and `/effort` sent alone, and **Choose another model** on a failure.

```mermaid
flowchart LR
  A[Shortcut, /model, or Choose another model] --> B{Whose chat?}
  B -->|a bot's own| C[Profile tab of the bot's page]
  B -->|any other| D[Model picker over the chat]
  E[Sign in, connect or install] --> D
```

The picker still opens over a bot's chat when its agent is missing or signed out, because you repair that there.

The daemon already left the bot's tool calls out of its chat. What remained was the line above the message box, which still gave a count and the newest call while a call waited for your OK. Both apps now leave that out, and the daemon no longer suggests `/model` and `/effort` in a bot's chat. Typing `/model` with a model's name still works.

On the phone, a bot's model can no longer be changed, because the bot's details there are read-only. Change it on the computer.

The phone, idle and waiting for an OK. Look at the message box, which has no model beside **Attach**:

![Idle on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/75227883e193a30a369ed3f34f900d2a319322d50d7feb561b02ff8ed0fd6676.png)

![Waiting on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/64854da6b220d169397ad39b4bc1771c391f3e51b2585567419986ad84c7525c.png)

The desktop while a call waits for an OK, with no count and no call named in the line above the message box:

![Waiting on the desktop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/485d3c54d49111575bff07de0f978892494bcaa05a97bc5a1c1c3d4047bb29f2.png)

The desktop after pressing **Choose another model** on a failure. The Profile tab of the bot opens:

![The bot's Profile tab](https://land-feed.caketroll.cloud/m/SolenesInc/attn/414990bfeec318d5278f38d0c4c9ad197a8ac6dd98e1bef5c32d05ae68a11ae3.png)
