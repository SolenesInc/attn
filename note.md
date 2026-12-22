Paste a screenshot into a chat. ⌘V in the composer adds a thumbnail, Return sends it to the agent as an image with or without words, and the message keeps showing it. It works for Claude Code and the ACP agents, and for chats on an outpost.

Two thumbnails in the composer:

![Two pasted pictures above the words in the composer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/664592be34e1ee741c0659f6dacf205559255877770a8024bb223b829c2fe11c.png)

The sent message after the app restarted, with the bytes the mock agent received:

![The sent picture in the message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/88a2d7e00a8cec0d71f363961f01ce75028970514d413f226074ac5fd8c7c385.png)

A 3.9 MB picture in a chat on a Linux outpost:

![A picture in a chat on an outpost](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b4ae3fd5c986b31188eb780092a59a589803d767026df482c00406b2e525f30a.png)

The machine that runs a chat keeps its pictures in `<data root>/chat-pictures` until the chat closes, so they stay with the chat when the home moves. A picture can be up to 20 MiB. Dropped files and the phone are not covered.
