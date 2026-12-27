use std::fmt;

use attn_protocol::AgentCloseResult;
use attn_rt::BoxFuture;

/// Why a session does not close, with the code that a command gives.
pub struct CloseRefusal {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for CloseRefusal {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

/// What is left to do once the caller has its answer: end the terminals of the closed session.
pub type Finish = BoxFuture<()>;

pub type Closing = Result<(AgentCloseResult, Option<Finish>), CloseRefusal>;
