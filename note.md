# A worktree test now waits for its plugin to be gone

`TestAWorktreeStaysWhenItsSetupCannotBeSavedWhole` checks that a worktree stays when the plugin that set it up has left. It asked for the delete right after hanging up, so a slow daemon could still count the plugin as connected. It now waits until the app shows the plugin as gone.

The test had not failed in CI. It was found by slowing the daemon's drop of plugin and phone connections by 300 ms and running the 215 tests that use either: this was the only one that depended on the timing.
