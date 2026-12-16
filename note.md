Automatic return to a missing worktree (first unit of restore-before-start).

Verification:
- New wire tests: reopen in the original subfolder after removal outside attn; refusals for a tag-only branch, branch checked out elsewhere, occupied path, subfolder missing from the branch, unknown root, and a path replaced by another checkout; seed Resume and seed mail (delivered once); two concurrent reopens. -race clean.
- Live on a non-production instance: a mock Claude session in a nested worktree, closed, worktree moved away by hand; `attn session show` offered reopen and `attn session reopen` recreated the worktree and resumed in the subfolder.
- make lint-go, scripts/check-agent-docs.
- One adversarial reader: its P1 (a transient check error blocked mail permanently) and two P2s are fixed with tests.

Known limit: the routed recreate on an outpost has no deadline yet.
