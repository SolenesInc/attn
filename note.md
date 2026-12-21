The SDK parity test `lifecycle/return-mid-turn` no longer fails now and then and blocks unrelated landings.

The replay driver could run a permission callback while its reader was still taking the message that came before the request, so the scenario returned one message early. A callback now waits until the reader took everything yielded before it, as in the reference SDK. Only the test driver changes behavior; `AskOrder` in `internal/claudesdk/query` carries one more number for it.

The subtest under `-race`: 44 of 200 runs failed before, 0 of 200 after.
