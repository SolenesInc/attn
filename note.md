A chat whose agent answered its first prompt before attn finished starting it stayed "working" forever: its turn reports reached the daemon before the launch recorded the chat's run, and the run fence discarded them. This is the flaky outpost chat-talk stack test on main.

Harness turn reports now wait while their run's launch is open, as the plugin driver's own reports already did. A chat's launch finishes once the chat has started, and that replays the held reports.
