Two inputs that would have stopped the Rust daemon no longer do. It is in no app, package or release yet, so nobody met them.

**A note with a tag and a comma in its front matter**, such as `title: [!x, a]`. The YAML library that the Rust code uses panics on it, and a panic stops the Rust daemon on purpose. A note like this in a watched Notebook could have stopped it again after each start. The panic is now an error of that one note, which is then shown whole, its front matter as text. The Go daemon reads such a front matter. Three million made-up texts found no other panic.

**A path with thousands of folders in it.** Making the missing folders of a path took one nested call for each, and about 2,000 of them overflowed the stack of a thread. The folders are now collected in a list first.
