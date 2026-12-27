Building the daemon for tests now goes through mbx, the tool that shares compiled crates, on every machine that has it.

All worktrees of a machine build the test daemon in one shared folder. Earlier tonight that folder was set to plain Cargo, because agents with and without mbx kept making each other's C libraries compile again. Any one fixed choice stops that. The gate's own clones already pick mbx for the whole machine, and the shared folder now asks the same helper.

After a small edit, one crate compiled and the build took 54 s on ai-sandbox, also for an agent without mbx in its PATH.

An agent's test build now also waits its turn with the Rust builds of landings, so the two no longer compile beside each other. The price is that one can wait for the other.
