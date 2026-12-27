use attn_foundation::launchcontract::ApprovalRoute;
use attn_terminals::ptybackend::SpawnOptions;

pub fn reviewer_in_loop(options: &SpawnOptions) -> bool {
    ApprovalRoute::read(&options.approval_route).is_some_and(ApprovalRoute::reviewer_in_loop)
}
