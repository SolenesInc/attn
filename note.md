Three fixes to the repository resolver behind `repository_resolver_enabled` (off by default), ahead of routed starts (s-cgkv8a):

- Two resolves of one missing repository started together now both succeed with the one clone; the second used to fail its rename onto the first's folder.
- A clone at a recent location that is removed and cloned again is found by the next scan again.
- `--repo host/owner/name` scans its machine before the delegation is accepted, as `owner/name` did, so a machine that cannot list its repositories refuses at once.

Also: routed refusals read as the refusal alone ("bridge call call rejected:" is gone), and drive-attn's `outpost.sh` works without a Sigma checkout.
