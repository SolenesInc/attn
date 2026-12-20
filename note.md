Moves the last four needsBubble tests of s-87nsd3 (plot s-16pv4z) to program mode:
- the routed-pick deadline subtests
- the repositories-read cases (unknown clones, late listing)
- the home disk-stall machines read

Two pass points, approved by the Orchestrator on s-16pv4z, let a test advance the step clock only once the home holds the answers that must beat the deadline:
- machine-answered:<kind>:<machine>, with "here" for the home
- shared-call-joined:<name>

What the daemon does is unchanged. With ATTN_PAUSE_SOCK unset, a point costs 85 ns and one allocation per machine answer, and nothing reaches one while the daemon is idle.

The fake far outpost now answers each bridge call concurrently, as real outposts do. The inline fake held a vitals call behind a stalled scan, and that broke the late-clones deadline case 1 time in 30.

Checks run:
- The four tests ran 30 times and once under -race.
- The two deadline subtests ran 40 times each.
- Every test in the routed, machines, processes and model-scope files ran once.
- make lint-go passed.
- verify-tests and an adversarial reader found nothing.
