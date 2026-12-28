# Finished chat workers close and can come back

A bot's worker that runs as a chat now closes by itself when its work is done, like one that runs in a terminal. Before, it stayed open for good, because a chat lost its log when it closed.

attn now keeps the log of a closed worker's chat, so a message from the bot opens the worker again with its rows and its conversation.

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> Closed: the work is done and the bot read the result, or the user closes it
    Closed --> Open: the bot writes to it, or the user opens it
    Closed --> [*]: 30 days after the close, or the bot is removed
```

- The 30 days start again at each close. They match the time after which Claude Code deletes a conversation.
- The chat's folder and the refs that it keeps in a repository go with the log.
- A closed chat that is no bot's worker still loses its log at once.
- When the conversation of a closed worker is gone, terminal workers included, `attn agent msg` refuses the message at once and says why. Before, attn kept the message and tried again and again.
- A message that arrives while a chat still closes waits for the end of the close, so that the close cannot end the chat that comes back.
