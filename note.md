The plays that take a chat back now pass on every machine. Eight of them failed on CI and passed where they were recorded.

A play runs a chat against a stand-in agent program and compares what attn stores with recorded values. The id of some messages ends in the place where the message stands in the program's journal, a file that begins with the program's process id. On CI a process id has five digits, and where the plays were recorded it has seven, so every place in the file moved by two: `m/<agent>/7404/0` instead of `m/<agent>/7406/0`.

The play tests already give each such place as it would be with seven digits. They left out ids that end in two numbers, because for other agents the first of the two is something else. Claude Code's messages that arrive whole have such an id too, and the plays that go back are the first to hold one. The tests now correct those as well. The recorded values and attn itself did not change.
