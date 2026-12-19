package claudesdk

import "time"

const (
	// CloseGrace is how long the SDK waits after it ends stdin before it sends SIGTERM: 2,001.1 to 2,021.0 ms in
	// lifecycle/close-stubborn-cli, close-cli-dies-on-sigterm and return-stubborn-cli (docs/internal/sdk-contract/lifecycle.md).
	CloseGrace = 2000 * time.Millisecond
	// KillAfter is how long it waits after SIGTERM before SIGKILL: 4,999.9 to 5,032.6 ms in the same scenarios.
	KillAfter = 5000 * time.Millisecond
	// InitializeBudget is how long startup() waits for the initialize answer when its caller gives no budget: 60,000 ms,
	// the default in startup()'s initializeTimeoutMs doc in sdk.d.ts 0.3.353. A given budget of 1,000 ms ended stdin
	// 995.2 to 1,009.6 ms after initialize in lifecycle/initialize-never-answers-startup.
	InitializeBudget = 60 * time.Second
)
