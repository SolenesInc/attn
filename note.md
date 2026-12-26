# The Rust daemon starts with fewer connections and gives freed memory back

- A start read the store once per hop to a database thread for each open terminal, and opened 34 SQLite connections before it was ready. It restores the monitors on one database thread now, and opens a reader only when all those at work are busy.
- glibc kept what the daemon freed. After work, the daemon hands it back at most once a minute, on a tick it already has, and never while idle.
- A loud producer of the bus is reported once at start, not twice.
- rusqlite 0.44 brings SQLite 3.55.0. The one before prepared a query with a join and `= ?` again on every run.

## Checked

- The whole list of 2,583 Go tests, clippy, and the cargo tests of the six crates touched, on these commits over f27dd2dd46. main has only changed tests and CI since.
- For the SQLite upgrade alone: the comparison with the Go daemon, and one made-up home that went from Go to Rust, back, and again, with every database checked at each step.
- Independent agents read both changes and found no P0 or P1.
- macOS's list starts with this landing. No Update is recommended before it is green.
