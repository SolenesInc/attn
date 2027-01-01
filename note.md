A test that could hang CI for 20 minutes now cannot. Nothing in the product changed.

The test checks that attn keeps the conversation of a bot's closed worker for 30 days. It closed the worker, moved the clock 29 days, and waited for the bot's own program to stop, which attn does after 15 idle minutes.

Closing a worker also tells its bot, and the bot answers. If that answer was still being written when the clock jumped, the bot's idle time began after the jump, on a clock that no longer moved. The 15 minutes never passed.

```mermaid
sequenceDiagram
    participant Test
    participant attn
    participant Bot
    Test->>attn: close the worker
    attn->>Bot: your worker was closed
    Test->>attn: move the clock 29 days
    Bot->>attn: answered, idle from now
    Note over Test,attn: the clock stands still, so 15 idle minutes never pass
```

The test needed that wait only to tell the end of the bot's program from the end of the worker's. In the new version, written in Rust, the bot runs on Codex, whose idle program attn leaves running. Only the worker's program ends, and the bot can take as long as it likes.
