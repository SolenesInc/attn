pub mod delegation_operation;

/// What this feature keeps while the daemon runs.
#[derive(Default)]
pub struct Delegation {
    pub start_picks: attn_machine::start_picks::StartPicks,
    pub operations: delegation_operation::Operations,
    /// Held from the admission of a start until its agent runs, so that the next start sees it in the checkout.
    pub checkouts: tokio::sync::Mutex<()>,
}
