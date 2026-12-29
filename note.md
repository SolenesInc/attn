**The home-move test no longer hangs on a busy Mac.** `TestAHomeMoveWrapsUpTheHomesAgentsBeforeItMoves` writes a Notebook file and waits for the outpost's copy. While other files change a lot, macOS can hold back the event for that write for minutes, and the sync engine then finds the file only in its hourly scan of the whole folder.

Test worlds on a Mac now have the engine scan every 5 seconds; on Linux they keep the hour, so a broken file watcher still fails a test. Users keep the hourly scan, so on a busy Mac a Notebook change can still reach the other machine late while attn shows it as in sync. That is a known gap, left as it is on purpose.

With heavy file activity, 2 of 6 runs failed with the hourly scan and none of 12 with the 5-second one.
