attn's tests now run against an attnx server that waits for attn's `hello` before it goes on with unfinished work. This repairs a test on `main` that failed now and then: a busy chat ended with "signed out" after its server was replaced.

The fault was in attnx, not in the test. attn sends the provider keys in `hello`, the first command on the server's socket, and keeps them out of the server's environment. A new server used to go on with the chats of the last one as soon as it started. When a chat asked the model before `hello` was read, it had no key, and its run ended.

```mermaid
sequenceDiagram
    participant attn
    participant server as New attnx server
    participant model as Model
    Note over server: Before: the run asked the model here, without a key
    attn->>server: hello, with the keys
    Note over server: Now: unfinished runs start here
    server->>model: The run goes on, with the key
```

With a server made to accept attn one second late, the old attnx failed the test 3 of 3 times and the fixed one passed 3 of 3.

attn pins this attnx for its tests only. People get the fix with the next attnx release. The server for a whole profile is off by default. The pin also brings in the attnx commit that builds on tireless, the repository its session code moved to. That commit changes nothing stored and no protocol.
