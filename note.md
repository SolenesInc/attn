# Terminal views list in the order they were saved

A terminal view is attn's record that a terminal shows what a harness's own server runs, such as an OpenCode conversation. After a restart attn reads these records back, oldest first, and reopens each one. Two views saved within the same second could come back in the wrong order.

attn stores the moment of the save as text and drops trailing zeros from its fraction. Sorted as text, `Z` comes after every digit, so the shorter text landed last:

| Saved | Stored moment | Place before | Place now |
| --- | --- | --- | --- |
| first | `00:00:00Z` | 4 | 1 |
| second | `00:00:00.12345Z` | 2 | 2 |
| third | `00:00:00.123456Z` | 1 | 3 |
| fourth | `00:00:00.2Z` | 3 | 4 |

The list now sorts the moment without its `Z`, in Go's store and in the Rust one. What is stored does not change, so records from older versions list in order too, with no migration.

This turned CI red on macOS, whose clock counts microseconds and so often ends a fraction in a zero. Some other lists sort trimmed moments the same way. They are not changed here.
