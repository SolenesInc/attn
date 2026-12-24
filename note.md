When the Rust daemon gives up on a question to Codex, the code that asked can now tell why: its time was over, it was cancelled, or the connection was lost. Before, the first two arrived as plain text, like any other failure. The Go daemon tells the three apart, for example to say "its app-server did not answer within" a limit instead of showing a raw error.

Nothing asks Codex through the Rust client yet, so nobody saw the fault. The part that will is converted in the next phase.
