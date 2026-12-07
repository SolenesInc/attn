Update testing strategy docs (Kernel-first order, materiality bar, rolling v0.15.0 migration floor, extend-before-adding bug fix rule) and prune `scripts/landing-tests` `group go` from 137 to 30 entries using the 300-passing-revisions / 60-green-day TTL (`test-history select` already re-adds recent main failures dynamically).

Verified:
- `./scripts/check-agent-docs`
- `bash scripts/land_test.sh` (`landing fast gate: OK`)
