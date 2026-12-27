use attn_rt::keyed::Answered;

pub const MAX_PTY_DIM_VALUE: i64 = 65535;

/// Held by a send to an outpost until its answer has come.
pub type Unanswered = Option<Answered<String>>;
