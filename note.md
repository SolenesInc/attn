# Print the new machine_processes fields in the Rust daemon's machine commands

`TestTheMachineCommandsOfTheRustDaemon` failed on `main`. It compares what Go prints for every command one machine runs for another with `rust/attnd/testdata/machine_commands.json`, which the Rust daemon's test then reads back.

b970c11bed added `each` and `expand` to `machine_processes`. def3611b92 landed after it with a file printed without them. The full `machine_processes` call in the file now holds both, as Go prints it.

Only this test data changes. The Rust daemon already handles both fields since 11d43e37da, and its half of the test passes on the new file.
