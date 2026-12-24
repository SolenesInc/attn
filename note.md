A test about unreachable machines no longer fails now and then on a busy computer. Only the test changes.

When another machine that attn uses goes silent for a minute, the app shows "no frame for 1m0s", and attn tries to connect again at once. The test's stand-in for that machine refused the new connection so quickly that both messages could merge into one, and the test then waited for a message that never came. The stand-in now stays silent until the app has shown the first message.
