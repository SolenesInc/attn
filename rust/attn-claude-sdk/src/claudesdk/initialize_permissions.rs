use super::opt::Raw;
use super::{Options, optional};

pub(super) fn init_ask_when_auto_mode_cannot_check(o: &Options) -> Option<Raw> {
    optional(&o.ask_when_auto_mode_cannot_check)
}

pub(super) fn init_plan_mode_instructions(o: &Options) -> Option<Raw> {
    optional(&o.plan_mode_instructions)
}
