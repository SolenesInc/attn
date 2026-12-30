# A branch test waits for the right moment

Since [556bfb4088](https://land-feed.caketroll.cloud/SolenesInc/attn/556bfb4), a chat counts all of its branches while a message from its start still waits for the agent. One test took that moment for the end and failed. It now waits until the message has its place, and then counts the branches. attn itself does not change.
