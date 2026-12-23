# A race in the attnx compaction test

`TestACompactionWhoseAttnxCannotStartAgainFailsAndTheChatGoesOnOnceItCan` failed once in CI. It took the end of the first run for the end of the compaction, and read the chat too early. It now waits for the first run's end. 2 of 60 runs failed before with `GOMAXPROCS=2`, and none of 180 after. No product code changes.
