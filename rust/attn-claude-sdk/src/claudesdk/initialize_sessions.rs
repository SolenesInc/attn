use super::opt::Raw;
use super::{Options, optional};

pub(super) fn init_title(o: &Options) -> Option<Raw> {
    optional(&o.title)
}
