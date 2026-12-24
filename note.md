# The links test no longer fails at random

One of the tests that hold the Rust daemon to Go's behavior went red on main about once in 975 runs, with nothing wrong in either daemon.

The test runs Go through hundreds of update and connection scenarios and compares what happened with a recorded file. Names and ports that change on every run are first replaced with fixed words. Two values got past that:

| Random value | Recorded | What a bad run gave |
|---|---|---|
| A temporary folder whose random number was short | `.build-N` | `.build-99288` |
| The test's own server on port 34567, whose digits are inside the made-up port 1234567 | `port=1.234567e+06` | `port=1.2{port}e+06` |

The replacement now takes a random number of any length, and the made-up port is 7777777, which contains no port that exists.

A failure of any test that compares Go with a recorded file now prints the line and the text around the first difference. The red run on main printed neither, so that it failed by one of these two is inferred, not proven. If there is another cause, the next failure will name it.

The Rust half of the test also failed on any machine whose default file permissions let the group write, because it made its folders before setting the permissions it expects. It now sets them first.
