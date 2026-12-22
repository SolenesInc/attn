8 more tests that use a fake terminal now run against the daemon program instead of inside the test process: two schedule tests, the analytics outbox, the usage of a taken-over conversation, a member's pull request watch, a quick capture sent mid-turn, and two supervisor waits across a restart.

To make that reliable, two pieces of work the daemon does after it has answered now hold the test clock: applying an agent's new conversation, and the first look at its transcript. Bus facts, document writes and the analytics outbox are dated by the same clock. In production that clock is real time, so users see no difference.

Also fixed: `TestQuitAppPIDRevalidatesOwnershipBeforeSignalling` failed about 1 in 250, because its helper returned before the child process was running.
