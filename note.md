A reloaded agent no longer closes by itself. A reload starts a new terminal under the old terminal's ID, and the PTY host's exit event named only that ID, so an exit the daemon read late ended the new agent. The host now names the run in its exit, state and title events, and the daemon drops an event of a run that has been replaced.

Terminal hosts outlive updates, so a host from an older build still names no run. The daemon then asks that host whether the terminal is running before it believes an exit. Late states and titles from such a host are still taken as before.

The two late-exit tests now run the daemon as a program. They were the last users of in-process mode, which s-brre0b deletes.
