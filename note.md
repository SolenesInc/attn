A test of phone terminals on `main` hung now and then for a minute. It no longer does.

The test checks that a phone which falls behind while its first screen is being taken gets a newer screen. It assumed the phone had fallen behind as soon as *another* phone had seen all the output. When the machine was busy that was not yet so, and the test waited for output that would never come.

It now waits for the moment itself: attn announces to tests when a phone's terminal falls behind, as it already does for chats. Outside tests that does nothing.

| With the slow phone's reader held back | result |
|---|---|
| old test | hangs for 60 s |
| new test | passes |
| new test, with attn's protection removed | fails, as it should |

It failed in the full run of 82699992e9.
