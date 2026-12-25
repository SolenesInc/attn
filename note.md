Four faults of the Rust chats that an independent review found. attn's Go daemon is not touched, and no app holds this code.

- What a chat must finish now finishes when its caller leaves. In Go a call runs to its end. In Rust a call that nobody waits for any more is dropped, and a launch, a message, a stop or a switch could end in the middle. Every such call of a chat now runs on the daemon's lifetime, and its caller waits for the result.
- Five plays drop each order right after it begins and expect Go's values. All five failed before.
- The scans of `PATH` in the chats and adapters run as looks outside, so a folder on a dead network disk no longer holds the threads for attn's own files. The path to attn itself is looked up on `PATH` only when no better place has it, with the same answer.
