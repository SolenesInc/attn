# "Send anyway" also works from an earlier message

At 100% of a usage limit you can close the warning and send anyway. When you did that after going back to an earlier message in an Attnx chat, attn refused the message at the last step: "Your message is not sent." The message now goes to the model, as it does from the end of the chat.

- The permission still covers that one message. The next one is refused until you close the warning or the limit resets.
- When going back itself fails, attn forgets the permission.

This has been wrong since [fc475c58c4](https://land-feed.caketroll.cloud/SolenesInc/attn/fc475c5).
