use std::time::SystemTime;

/// When a schedule runs next, and Go's time.RFC3339 of it in the schedule's time zone.
pub struct NextRun {
    pub at: SystemTime,
    pub text: String,
}
