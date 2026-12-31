use std::time::Duration;

// 2,001.1 to 2,021.0 ms in lifecycle/close-stubborn-cli, close-cli-dies-on-sigterm and return-stubborn-cli.
pub const CLOSE_GRACE: Duration = Duration::from_millis(2000);
// 4,999.9 to 5,032.6 ms from SIGTERM to SIGKILL in the same scenarios.
pub const KILL_AFTER: Duration = Duration::from_millis(5000);
// 60,000 ms in sdk.d.ts 0.3.353; a given 1,000 ms ended stdin 995.2 to 1,009.6 ms after initialize.
pub const INITIALIZE_BUDGET: Duration = Duration::from_secs(60);
// 200 ms in SDK 0.3.356 ProcessTransport; measured 245 ms upstream vs 1,590.6 ms unbounded with a 1.5 s detached holder.
pub const STDERR_DRAIN: Duration = Duration::from_millis(200);
// 2,048 units in SDK 0.3.356 ProcessTransport diagnostic tail.
pub const STDERR_TAIL_LIMIT: usize = 2048;
