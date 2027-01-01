A landing no longer fails because its test folder moved while the tests ran.

When a machine builds through kiln, our shared build server, the finished test programs arrive in the worktree's `rust/target` folder and run from there. kiln does not take doc tests, so those go to the local `cargo`. On our machines that `cargo` runs through mbx, a build cache that likes to keep build folders in its own store. It found a plain `rust/target`, moved it away and left a link behind, while other tests were still running from it.

```mermaid
sequenceDiagram
  participant K as kiln
  participant T as rust/target
  participant C as config test
  participant M as local cargo with mbx
  K->>T: writes the test programs
  C->>T: notes its own folder
  M->>T: doc tests start, folder moves to mbx's store
  C->>T: starts a program, which now reports the new folder
  Note over C: two paths for one folder, the test fails
```

One landing on lynx failed this way on 1 January: a test expected a path under the worktree and got one under `~/.cache/mbx`.

Everything that lands through kiln now tells mbx to leave build folders where they are. mbx still caches compiled code as before. In two fresh worktrees side by side, the same tests failed without the change and passed with it, in 53 and 52 seconds.

A worktree whose folder is already a link keeps the link. The setting covers only landings: an ordinary `cargo` run by hand still lets mbx take over the folder.

The script test of the landing gate also runs to its end again. It had stopped early since 31 December, because its copy of the scripts lacked a file that they had begun to read.
