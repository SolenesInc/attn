The tests' stand-in for the app no longer loses a terminal's screen when a reload finishes in an unusual order.

Reloading a session sends the app two messages: the answer to the reload, and the news that the terminal has a new program. The news usually comes first. When the part of the daemon that tracks the session's state is saving at that moment, it holds back other news, and the answer comes first. The stand-in took the answer, believed it was still connected to the terminal, then dropped the screen when the news arrived and waited a minute for output that nobody sent. That is how CI failed in the test that moves OpenCode's server to a new executable.

The stand-in now connects again when the news arrives while it waits for a screen, as the real app always has. Nothing in the daemon or the app changes.
