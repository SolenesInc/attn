use attn_git::repository_places::FoundRepository;
use attn_machine::start_picks::StartReservation;
use attn_rt::{BoxFuture, CancelCtx};

/// Asks a machine whether it can start the agent.
pub type AskOffer<'a> =
    &'a (dyn Fn(CancelCtx, String) -> BoxFuture<Result<(), String>> + Send + Sync);

/// The machine that a start by repository goes to.
pub struct RoutedPick {
    pub host: String,
    pub found: FoundRepository,
    pub reason: String,
    /// None when there was nothing to choose.
    pub reservation: Option<StartReservation>,
}
