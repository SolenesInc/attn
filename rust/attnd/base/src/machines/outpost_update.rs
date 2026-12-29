use std::sync::Arc;
use std::time::Duration;

/// An install fails with the error of the build or of ssh, whichever it was.
pub type InstallError = Arc<dyn std::error::Error + Send + Sync>;

// A machine whose daemon starts says so within 5 s of each dial, and is dialed again 2 s later. One that says nothing for
// this long, about ten dials, is away.
pub const REJOIN_AFTER_LAST_WORD: Duration = Duration::from_mins(2);

// A tripwire for a daemon that hangs in its start. The slowest measured start copied its database for 190 s (s-jaqhfz).
pub const START_TRIPWIRE: Duration = Duration::from_mins(30);

pub const DID_NOT_CONNECT: &str = "did not connect again within 2 minutes";

pub const STILL_STARTING: &str = "was still starting attn after 30 minutes";
