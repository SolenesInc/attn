use super::opt::Raw;
use super::{Options, optional};

pub(super) fn init_agent_progress_summaries(o: &Options) -> Option<Raw> {
    optional(&o.agent_progress_summaries)
}

pub(super) fn init_per_task_stop_affordance(o: &Options) -> Option<Raw> {
    optional(&o.per_task_stop_affordance)
}
