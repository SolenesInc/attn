# Builds no longer wait half a minute for the protocol types

Every build of the daemon, the command line tool and the app first compiles the
types of the messages they send each other. That step took 37 seconds. It now
takes 7, and the crates that build on it load a quarter of the data.

| `attn-protocol` alone, debug build | Before | After |
|---|---|---|
| Time | 36.8, 35.3, 37.5 s | 7.5, 7.4, 7.4 s |
| Memory of the compiler | 2.9 GB | 0.8 GB |
| Data that every crate above it loads | 88 MB | 21 MB |

Measured with rustc 1.100.0 on one busy 24-thread Linux desktop, before and after in turns.

Rust programs usually let `derive(Deserialize)` write the code that turns JSON
into a struct. It wrote about 435 lines for each of our 1,281 message types,
558,000 lines that the compiler checked again each time. The types are generated
from a schema anyway, so the generator now writes one line per type instead: its
fields in order, and which of them a message must have. One reader, shared by all
types, does the rest.

```mermaid
flowchart LR
  schema[Message schema] --> generator[generate-rust-protocol.mjs]
  generator --> structs[1,281 structs]
  generator --> tables[one line of field names per struct]
  tables --> reader[one shared reader, object.rs]
  json[JSON message] --> reader --> value[a filled struct]
```

For `{"tool":"t","scope":"s"}` the reader starts from an empty message, looks up
each name in the sorted list of that type, and fills the field. A name it does not
know is passed over. A name given twice, a value of the wrong type, and, outside
the daemon, a missing field are refused.

What is accepted and refused did not change, nor did the words of the errors. The
old and the new code gave the same answer for 1,024,800 generated messages over all
types, among them messages with missing, unknown, repeated and null fields.

Reading a message costs slightly more time while attn runs: 0.6 to 2 microseconds
in a release build, such as 4.6 instead of 3.8 for a session.
