use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

use attn_rt::receive::PartError;
use attn_rt::{BoxFuture, CancelCtx};
use parking_lot::Mutex;

use crate::daemon::{Daemon, STOPPING};

/// What an outpost tells its home, in the order it happened.
#[derive(Default)]
pub struct HomeReportQueue(pub Mutex<Queue>);

#[derive(Default)]
pub struct Queue {
    pub waiting: VecDeque<HomeReport>,
    pub sending: bool,
}

pub struct HomeReport {
    pub name: &'static str,
    pub send: Box<dyn FnOnce(Arc<Daemon>, CancelCtx) -> BoxFuture<Result<(), Unanswered>> + Send>,
    pub done: Option<Told>,
}

/// Runs once the home has answered, and says whether it took the report.
pub type Told = Box<dyn FnOnce(bool) + Send>;

/// Why a call to the home has no answer.
#[derive(Debug)]
pub enum Unanswered {
    Stopping,
    Refused(PartError),
}

impl fmt::Display for Unanswered {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unanswered::Stopping => to.write_str(STOPPING),
            Unanswered::Refused(err) => err.fmt(to),
        }
    }
}
