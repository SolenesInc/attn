# Each Go test world has its own home folder

A test on `main` waited a minute for a prompt that nobody sent, because all fake Pi agents on a machine shared one file in the real home folder.

Pi keeps a map from each session to its file in `~/.pi/pi-acp/session-map.json`. attn reads that map when a chat goes back. CI runs several test processes at once, and a fake Pi in another process could empty the map just as attn read it. attn then gave the go-back up.

Every program that a test world starts now gets a home folder of its own, as in the Rust test worlds:

| | Test process | attn and its agents in the world |
|---|---|---|
| Before | the user's home | the user's home |
| After | the user's home | a folder of that world |

The test process keeps the user's home, because Playwright looks for Chromium there. The tests also stop adding fake sessions to a developer's real `~/.pi`.

With another program rewriting the shared map, the test failed in 2 of 6 runs before and passed in 18 of 18 after. This landing changes tests only. A separate landing will make attn itself read the map again while Pi rewrites it.
