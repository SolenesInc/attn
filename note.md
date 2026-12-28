A long daemon test can start Claude chats after its first minute again. Nothing changes for users.

A chat gives Claude Code 60 seconds to answer its first message. attn wrote down the start with its own clock and compared it with the time on each line that the program sent.

In a test, attn's clock stands still until the test moves it. The lines carry the real time of the machine. So after 60 real seconds, every new Claude chat looked as if its program had been silent for a minute.

| | Start | First line | Result |
|---|---|---|---|
| Before, 61 s into a test | 05:51:48 | 05:52:49 | "did not answer initialize within the startup budget" after 15 ms |
| Now | 05:52:49 | 05:52:49 | the chat answers after 40 ms |

The start, the messages to the program and the timer that ends such a wait now all use the time that the lines use. Outside tests both clocks are the machine's, so the limit stays 60 seconds.

A test that began 300 workers one after another found this: it stopped at worker 126.

No test guards it, because one would have to wait a real minute.
