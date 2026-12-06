# Routed-start wire tests no longer read the host's health

The routed-start wire tests used the real host's CPU, memory and disk as the home machine's. On a runner short of disk where tests keep temp files, or under memory pressure, the home read as strained and `TestAPinnedRepositoryStartsOnItsMachineWhileItIsTheBusiest` hung (#257). The tests now model the home as an idle machine. Nothing a user sees changes.
