use attn_protocol::SupportInputTrace;

use attnd_macros::methods;
use attnd_state::terminals::support_snapshot::{InputTraces, Traced};

pub const TRACE_CAPACITY: usize = 512;

#[methods]
impl InputTraces {
    fn append(&mut self, profile: String, mut entry: SupportInputTrace) {
        self.total += 1;
        entry.sequence = self.total;
        match &*profile {
            "" => self.of_no_profile += 1,
            _ => *self.of_profile.entry(profile.clone()).or_default() += 1,
        }
        if self.newest.len() == TRACE_CAPACITY {
            self.newest.pop_front();
        }
        self.newest.push_back(Traced { profile, entry });
    }
}
