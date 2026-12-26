# The Rust daemon no longer drops SQLite's lock on its databases

The daemon opened and closed the database file before every connection. On Unix, closing any descriptor of a file drops every POSIX lock the process holds on it, so SQLite's own lock was gone too. A program with an older SQLite that then opened the database and closed it deleted the `-wal` the daemon still wrote to. What was stored after that was lost at the next start, without an error.

The daemon now creates the file only when it is not there, and never opens an existing database outside SQLite.

## Checked

- `TestARunningDaemonHoldsSQLitesLockOnItsDatabases` asks the system who holds the lock on home.db and machine.db. On the user's Mac: 10 of 10 pass with the change, 10 of 10 fail without it, naming both databases.
- An independent agent read the change, ran the old and the new code against three versions of SQLite, and found no P0 or P1 in it. It looked for other plain opens of a live database in the daemon and found none that is likely; those that a person could provoke by naming the database itself come in a later change.
- On Ubuntu 24.04, 2,581 of the 2,582 Go tests of the Rust daemon pass. `TestAnOpenCodeServerMovesToANewExecutableOnlyOnceNoOtherTerminalUsesIt` fails, as it did before this change: its test client loses the screen after a late respawn, at the same rate on both commits compared (seed `s-1zrvmf`), and `s-afydzf` repairs that.
