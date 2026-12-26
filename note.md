# OpenCode shows as a CLI only where it can start as one

OpenCode runs in chats, and in a terminal only when that is turned on in the
settings. Two places still treated it as a CLI while it was off:

- The launcher's CLI side listed OpenCode when a connected outpost had it
  installed, and the start was then refused.
- Settings → Agents and models let you pick OpenCode as the default session
  agent. The launcher's CLI side then opened with nothing chosen.

A harness reports two things for each way it runs: whether it is installed, and
whether attn offers it. Both places now ask for both. OpenCode stays in the
launcher's Chat side, and comes back as a CLI when its terminal is turned on.
