# Going back in a Pi chat survives Pi rewriting its session map

Going back in a Pi chat could fail with "The chat did not go on from there: EOF while parsing a value at line 1 column 0". The words went back to the composer.

All Pi chats share one file, `~/.pi/pi-acp/session-map.json`, which names the file of each session. Pi empties that file and then fills it. attn read it once, and gave up when it was empty at that moment.

```mermaid
sequenceDiagram
    participant P as Pi, in another chat
    participant M as session-map.json
    participant A as attn, going back
    P->>M: empties it
    A->>M: reads nothing
    Note over A: before: gives the go-back up
    P->>M: fills it
    A->>M: now: reads again after 10 ms
    M-->>A: the session's file
    Note over A: the chat goes on from the earlier message
```

attn reads the map again for up to 2 seconds. The longest rewrite measured was 0.2 seconds, on a very busy machine. The same read marks where a run ended, so a place is no longer closed to going back because Pi was writing at that moment.

When the map stays unreadable, the message now names the file: "read Pi's sessions in /home/you/.pi/pi-acp/session-map.json: EOF while parsing a value".

Not fixed here: two Pi processes that write the map at the same time can drop each other's session from it. attn then says "Pi does not know the session any more".
