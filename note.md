The unshipped Rust store has two fixes that a review of it asked for. Nothing a person uses changes: no app, package or release contains it, and the Go daemon never calls it.

A keychain call that never answers, such as a locked keychain nobody unlocks, no longer keeps the Rust daemon from stopping. A secret that the keychain takes after attn gave up is deleted from it again, also during a stop.

The second commit adds proof that the features' tables read text that is not UTF-8 as Go does. Output of git, gh and ssh ends up in these columns, and one bad byte used to fail the whole read.
