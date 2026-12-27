# A broken app job fails the landing script's test instead of hanging it

The test of the landing script checks that the app's tests start while the daemon still builds. To do that, a stand-in for the daemon's build waits until the app's build has started. If the app's part died before that point, the stand-in waited for ever, and a landing that runs this test would have stood still without a message.

The stand-in now also checks that the app's part is still alive. If it is gone, the test fails and says "the app's job ended before its build started". Only the test changes; landings run as before.
