The test that checks what an outside agent can see across two profiles no longer hangs.

That test calls every command an outside agent may use, one after the other. One of them asks how busy the machine is. The daemon answers it after watching the machine for a short window, and the tests run on a clock that only moves when a test moves it. Until today the machine health setting was off in this test, so the command refused at once. Now machine health is on in every home, the command waits for its window, and nothing in the test ended it. The run then sat until the 20-minute limit.

The test now ends each window, as the other machine tests already do. Nothing changes in attn itself: on a real clock the window ends without help.
