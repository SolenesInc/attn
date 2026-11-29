attn now checks that a seed's wait can wake its tender. `attn seed wait` refuses a wait attn already knows cannot wake the tender: a closed tender's worktree is gone, its conversation can't resume, its outpost is unreachable, or it is a retired crew member. The refusal names the handover as the fix. An open wait carries `check` (`ok`, or `at_risk` with the reason), computed on each read. `seed show`, `seed ls --waiting` and `session list --tree` show "wake at risk".

`seed wait --pr <url>` waits on a pull request. It watches the pull request for the seed, moving the session's own watch there with its mode. So a tender that closes into a wait is resumed when the checks fail (the s-k3x35k incident).

Trade-off: the check computed on each read does not ask a plugin harness whether the conversation is still in storage (that is a slow driver call). A transcript deleted from harness storage still shows only at set time or at wake time.
