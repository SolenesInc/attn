Turning the Attn Stack off now removes its `a-*` skills from every harness's skill folders, including a harness that is off or uninstalled at that moment (such as Sigma), instead of only the harnesses offered now. Files a user wrote or edited in those folders still stay.

`attn workflow install` and Install attn-workflow in Settings → Skills now install attn-workflow alone and report only its paths, so a leaf folder attn cannot write no longer blocks repairing attn-workflow. The syncs at daemon start, at a setting change and before a delegated launch keep the leaves in place.
