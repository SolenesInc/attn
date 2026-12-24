use super::opt::{Raw, to_raw};

pub(super) fn init_subtype() -> Option<Raw> {
    Some(to_raw("initialize"))
}
