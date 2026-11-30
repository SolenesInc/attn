Two flaky tests on main were test bugs, now fixed:

- TestSharedHost_InterruptedProbeLeavesNoTerminalBehind listed the host's sessions as soon as the probe child ran. The host inserts the session only after the spawn returns, so the list could come back empty. The stalled probe child now waits for validation's nonce, which validation sends after the spawn reply.
- TestSharedCodexTile...OpensATurnWhenItIsReady waited for turn_owed after sharedCodexWaiting had already consumed the only frame that carried it, which happens when a prompt arrives before the launch settles. The helper now awaits waiting_input and turn_owed on the same frame.

Both tests now run before every landing (scripts/landing-tests).
