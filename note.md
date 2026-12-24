# A file sent between two Rust machines arrives whole

The Rust side of a bridge said "written" before a chunk was on its way. Whoever wrote a file and then ended it lost the last chunk, and whoever wrote and then waited for an answer waited for ever.

```mermaid
sequenceDiagram
  participant C as caller
  participant S as stream
  participant P as peer
  C->>S: write 10,000 bytes
  S->>P: 8,192 bytes
  S-->>C: written
  C->>S: end
  S->>P: end
  Note over P: before: 8,192 bytes<br/>now: "written" comes only after<br/>all 10,000 have left, then the end
```

An independent review found this and four more of its kind, each repaired with a test that failed before:

| What happened | Now |
|---|---|
| A channel opened just as its connection went waited for ever | It fails with "connection closed" |
| A screen that applied a message and then left was heard as only having left | Both are heard, in order |
| Inputs already answered lost their answers when the sender sent no more | The answers are sent first |
| A disk that says only at close that it kept nothing went unheard | The download, host key, update marker or preflight check fails with that error |

Only the Rust daemon will use this code, and it is in no release.
