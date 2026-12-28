**Every launcher lists each repository once.** The experimental **Repositories
on every machine** setting is gone, so every home now gets this launcher,
`attn delegate --repo`, and each machine's projects folder in **Settings →
Machines → Details** (including homes that had turned the setting off). With
an outpost added, **Enter** on a repository starts on its pinned machine, or
else on the least busy reachable machine that offers the harness. If that
machine has no clone, Attn clones the repository there first, so **Enter** can
start in a fresh clone without unpushed work from elsewhere. Press **→** or
**Tab** on a repository to pick a machine, clone, or worktree. In that list,
**Cmd+P** (**Ctrl+Shift+P** on Linux) pins a machine and **Cmd+D**
(**Ctrl+Shift+D** on Linux) sets a machine's default clone. Type `owner/name`
to clone a repository no machine has, or `<machine>:<name>` to start on a
specific machine. A home with one machine always starts there.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/956dc4486a55d4eb4031823c23c712068a1f901c449077689fbdc63ba145a728.png)

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bbb4e36d76da5c6b12fa0c8c91f7ef41483787b841c13fbcc62f4f2bc2655abd.png)

**Opening a pull request from Home finds the clone by its remotes.** Attn no
longer guesses a folder by name or requires a Projects folder to be set. It
finds any clone whose remote matches the pull request's repository, leaves
other repositories with the same folder name alone, and follows the launcher's
routing and cloning rules. With an outpost added, it can therefore start on
another machine.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a9de0d7240afc3d667236c846497be2eadcc083c9a576c2cef54502220f65376.mp4)

**Non-repository paths fail directly.** Passing a folder that is not a Git
repository now returns `repo path not found` instead of searching neighboring
folders for a repository of the same name.

**Launcher places and named-machine search.** On a home with one machine, a
repository's places footer no longer shows **pin machine**. Searching with
`<machine>:<name>` no longer probes folders on that machine. Repository folders
now show the same icon in every launcher list.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9f7b60cbc5e3ad468c162e6ebbd5087fcb33ad65409195fbf02edde989316070.png)
