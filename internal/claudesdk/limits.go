package claudesdk

import "time"

const (
	// CloseGrace is how long the SDK waits after it ends stdin before it sends SIGTERM: 2,001.1 to 2,021.0 ms in
	// lifecycle/close-stubborn-cli, close-cli-dies-on-sigterm and return-stubborn-cli (docs/internal/sdk-contract/lifecycle.md).
	CloseGrace = 2000 * time.Millisecond
	// KillAfter is how long it waits after SIGTERM before SIGKILL: 4,999.9 to 5,032.6 ms in the same scenarios.
	KillAfter = 5000 * time.Millisecond
)
