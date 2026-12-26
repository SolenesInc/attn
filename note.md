The Linux programs that CI and a release build now say which commit they come from. Until now they always said that their source had been changed.

attn names the source of a build by its commit, `git:<commit>`, when the checkout is clean, and by a hash of all files, `tree:<hash>`, when something in it was changed or added. The step that installs Zig on a runner told Zig to keep its cache in the checkout. Those cache files counted as added source, so every build after them looked changed. The caches now sit in the runner's temp folder.

| The daemon says | Before | Now |
|---|---|---|
| Source of a preflight build | `tree:…` | `git:83f8f84645…` |

The next step needs this: a public release will take the programs that its preflight already built, and it may only take programs from an unchanged commit.

Builds on your own machine are not affected.
