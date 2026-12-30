**A release now ships exactly the commit that was picked, while main keeps moving.**

The tag goes on the head of the release PR: the picked commit plus the changelog, the version and the manifest. Before, it went on the merge commit, so everything that landed between the pick and the merge shipped too.

```mermaid
flowchart LR
  P[picked commit] --> C[head of the release PR]
  P --> L[later work on main]
  L --> M[merge on main]
  C --> M
  C --> T([tag vX.Y.Z])
```

- CI, App acceptance, the full macOS run and the public Linux builds run once, on the push of `release/vX.Y.Z`. All must be green on the commit that gets the tag.
- Merge the release PR with a merge commit. A squash or a rebase is refused, and so is "Update branch".
- v0.19.0's first PR was squashed and never tagged, so v0.19.0 can be cut again with the same version. The changelog compiler now folds in the sections written on main by hand since the last pick, whatever their date.
- Trade-off: a changelog entry that lands on main after the pick can conflict with the release PR. An admin then resolves it in the merge commit; `docs/internal/making-a-release.md` has the steps.
