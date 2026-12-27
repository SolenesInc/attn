use std::time::Duration;

use attn_harness::harness::Spare;
use attn_rt::clock::FuncTimer;
use tokio::sync::Mutex;

/// Held while a spare starts or ends, so a call that comes meanwhile takes that spare instead of a second one.
#[derive(Default)]
pub struct SpareSlot(pub Mutex<Slot>);

#[derive(Default)]
pub struct Slot {
    pub ready: Option<ReadySpare>,
    pub last_use: Option<Duration>,
    pub expiry: Option<FuncTimer>,
}

pub struct ReadySpare {
    pub harness: String,
    pub spare: Box<dyn Spare>,
}
