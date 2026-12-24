The Rust daemon being built beside the Go one now reads letters, digits and upper and lower case the way Go does, so both would put the same words into a document's search index. Nobody sees a change today: no build of attn includes the Rust daemon.

Before, the Rust document store used older Unicode tables than Go to decide what is a letter, and Rust's newer ones to lower a word. About 4,600 characters counted as letters in Go and not in Rust, mostly ones added in Unicode 17.

Go prints its answer for every code point, and the Rust test compares all of them. When Go moves to a newer Unicode, that test fails.
