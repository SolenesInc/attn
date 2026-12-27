# Landing machines also build the debug attnd in the shared folder

dde3dfbff0 gave the debug `attnd` one build folder per machine, except in CI. It asked for `CI`, but attn's own runner script sets `CI=true` for each command on landing-runner and attn-linux. So the two machines with the least memory did not take turns: on 27 December three builds ran together on attn-linux and the kernel killed one.

| Where | `CI` | `GITHUB_ACTIONS` | Before | After |
|---|---|---|---|---|
| A worktree | not set | not set | shared folder, one at a time | the same |
| landing-runner, attn-linux | true | not set | `rust/target`, all at once | shared folder, one at a time |
| GitHub | true | true | `rust/target`, which its cache keeps | the same |
