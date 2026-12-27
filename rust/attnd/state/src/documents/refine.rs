use attn_rt::cancel::CancelGuard;

pub struct Refining {
    pub _stops: CancelGuard,
    pub run: u64,
}
