# The Rust git code survives folders nested thousands deep

No app or package changes, because the Rust daemon is in none of them.

A build that goes wrong can put thousands of folders into each other. When attn removes or looks through such a checkout, Go goes on to the end. The Rust went into each folder with a function call of its own, ran out of stack, and that ends the whole daemon.

| Folders in each other | Go | Rust before | Rust now |
|---|---|---|---|
| 2,000 | removed | removed in a release build | removed |
| 4,000 | removed | the program ends | removed |
| 5,000 | removed | the program ends | removed, and held by a test |

Both walks keep the open folders in a list now. A separate reader compared them with Go's and found no other change in behavior.

Rust still keeps one file open for each level, as Go does. Go raises its own limit on open files when it starts, and the Rust daemon does not yet. The Builder of the Rust base has that.
