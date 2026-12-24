# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place.

## All packages

- Go's tests one by one. Go prints the values (`internal/rustvalues/links_values_test.go`, `internal/bridge/rust_values_test.go`) and what each update, build, install and check leaves behind when it is broken at each step (`internal/rustvalues/links_steps_test.go`), and the tests here compare. A Go side and a Rust side of a bridge speak with each other in `internal/bridge/far_side_test.go`, through `examples/bridge_driver.rs`.
- The words of Go's JSON, HTTP and SSH libraries. The words are those of the Rust libraries. attn's own words around them are Go's.
- A field whose name differs only in case is read as missing, and a message with a field that is given twice is refused. Neither attn nor its phones write them.

## bridge

- The transport over SSH (`transport_ssh.go`, `DialConfig.SSH`), which leaves attn on 2027-01-21. A peer that speaks SSH is reported as an older build, and an answering side refuses it.
- `Answer` without a context. Only Go's tests call it. `answer` takes one.
- Options in front of a pinned key, and keys of other types than Ed25519 and ML-DSA-65. The line counts as no key. attn writes neither.
- A JSON value of a call or a courier that does not end its line. attn writes one value to a line.
- An open that is cancelled at its pause point still goes to the peer in Go. Here it is not sent.
- `null` and `[]` are one for the lists of a terminal's screen. `null` is written, and both are read.
- A close that waits until the ssh under the connection has ended. The close ends the ssh, and the daemon's stop waits for it.

## outpostssh

- The end of reading at a line longer than 64 KiB. The line is read whole.
- Pattern characters in `ATTN_HARNESS_CONTROL_ROOT`. They stand for themselves.

## outpostbuild and selfupdate

- The order in which the checksums of a release are compared, which changes from run to run in Go. It is attnd, attn, attn-pty-host.
- The address that a cancelled request had been led to. The error names the one that was asked first.

## preflight

- Nothing beyond what holds for all packages.

## protocol/homegateway

- `null` for a required list that is empty. `[]` is written, and both are read.
- The shortest form of a number that is whole in a field for fractions: `1.0` where Go writes `1`.
- `null` as an item of a list of strings. The message is refused, where Go reads an empty string.
- The rounding of numbers to a float64 in a value of any shape. They keep the form that they came in.
- The name of the mistyped field in the error of a phone's command, which `internal/daemon/home_gateway_commands.go` puts into its answer. The error says what was found and where.
