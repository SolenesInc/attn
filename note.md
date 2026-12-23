The Agent SDK parity harness has a small set of runs against Anthropic's real API. They used to sign Claude Code in to a subscription test account. No scripted run signs in to a subscription any more: these runs take an API key, and stop before the first prompt when the CLI reports any other sign-in.

The key will live only in a GitHub secret, read by the new `SDK parity accounts tier` workflow. It starts by hand from `main` and takes the branch to test, so a version bump is tested before it lands. `bump --verify` no longer includes these runs.

Trade-off: nothing automated now covers behaviour that only a subscription shows, such as its one-hour prompt cache. The secret is not stored yet, so the workflow fails until it is.
