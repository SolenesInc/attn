use std::collections::{HashMap, VecDeque};

use attn_protocol::SupportInputTrace;

#[derive(Clone)]
pub struct Traced {
    pub profile: String,
    pub entry: SupportInputTrace,
}

/// The newest inputs that the app traced. It keeps their size and never their text.
#[derive(Default)]
pub struct InputTraces {
    pub newest: VecDeque<Traced>,
    pub total: i64,
    pub of_no_profile: i64,
    pub of_profile: HashMap<String, i64>,
}
