# Sharing a build cache no longer mixes up two worktrees of attn

A build cache that serves several worktrees can now be used with attn without
one worktree getting another one's database migrations, prompts or terminal
library. Nothing changes for a normal build.

Five of attn's packages run a small script before they compile. Three of them
write a list of files to include, such as every migration. That list named each
file by its full path, so it was only right in the worktree that made it. The
other two print where the terminal library lies.

A cache such as mbx keeps the result of such a script and hands it to the next
worktree that asks. It checks first whether the result names the worktree, but it
only looks for paths inside `rust/`. The migrations lie one level up, in
`internal/`, so it took the list as safe to share:

```mermaid
flowchart LR
  subgraph before [Before]
    A1[Worktree A: list says A/internal/...] --> C1[(Shared cache)]
    C1 --> B1[Worktree B compiles A's migrations]
  end
  subgraph after [After]
    A2[Worktree A: list says package folder + ../../internal/...] --> C2[(Shared cache)]
    C2 --> B2[Worktree B compiles its own migrations]
  end
```

The list now names each file from the package's own folder, which every build
fills in for itself.

To check it, two worktrees at the same commit built through one mbx cache. Then
one migration changed in A only, and B built again:

| Build scripts | Generated files in B that name A | A's change compiled into B |
|---|---|---|
| before | 10 | yes |
| after | 0 | no |
