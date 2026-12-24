A second reader compared the Rust daemon's network code with the Go code and found five faults, now fixed. The Rust daemon is in no app or release yet, so nobody met them.

- Stopping attn could wait for ever on Codex, when Codex had stopped reading an answer, and on a language server that was still starting or had stopped reading.
- A pairing code stayed in the list after the window that asked for it had gone away.
- A language server setting written as a list, not as an object, was accepted.
- A `NO_PROXY` entry such as `::ffff:192.0.2.0/120` had no effect.
