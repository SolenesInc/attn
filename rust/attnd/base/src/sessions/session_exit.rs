use attn_machine::jobs::{EnqueueOptions, NewJob};
use attn_session_monitor::Exit;

/// Closes a session whose program ended normally. Its key is the session.
pub const KIND: &str = "session_exited";

pub fn ended_normally(exit: &Exit) -> bool {
    exit.code == 0 && exit.signal.is_empty() && !exit.stopped
}

pub fn close_job(session: &str) -> NewJob {
    let options = EnqueueOptions {
        unique_key: session.into(),
        ..EnqueueOptions::default()
    };
    NewJob::new(KIND, options)
}
