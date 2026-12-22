If attn restarted in the short moment after an agent's terminal started but before attn recorded the launch as finished, the next start tried to open the same terminal again and failed with "session … already exists", although the agent was running. This hit delegations, handovers and ordinary starts. On an outpost the delegation completed, but its session stayed in "launching".

attn now asks whether the launch's terminal is running and finishes the launch on it. Retry does the same for a launch that had already failed this way.

The first gate run failed on two tests this change does not touch: `TestOutpostCopyFollowsTheHomeForItsTerminalsOnly` (owner s-e0dfms) and `TestPluginCommandsReplaceReloadAndUpdateAHarnessWhileItsSessionTakesInput` (owner s-mtyhqv). `land` records one acknowledged flake, so both are named here.
