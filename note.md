One of the chat tests on `main` failed now and then because it raced with the chat. It no longer does.

The test plays a recorded chat against attn's real chat code. In one step it gives the chat new instructions, and in the next it tells the chat to look. A chat also looks once more on its own after everything it writes down. When that last look came a moment late, it saw the new instructions one step early, and the test failed.

The test now waits for that last look before it changes anything. No expected value changed, and attn itself is unchanged.

| `agy_work::as_recorded`, with the late look forced | failed |
|---|---|
| before | 12 of 12 |
| after | 0 of 12 |

It failed in the full run of 82699992e9. My change of today that runs 16 of these tests at once made it likelier.
