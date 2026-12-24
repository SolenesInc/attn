mod groups;
mod manifest;
mod materialize;
mod plan;

pub use groups::{GroupState, live_groups, prune};
pub use manifest::{
    DROP_REASON_DOCUMENT_ONLY, DROP_REASON_EMPTY, DROP_REASON_NO_PANE_ROW, DROP_REASON_NO_SESSION,
    DROP_REASON_SESSION_CLOSED, DroppedPane, DroppedPlacement, DroppedWorkspace, Group, Manifest,
    PHASE_COMPLETE, PHASE_LAUNCH_REQUIRED, PHASE_PLACEMENT_REQUIRED, RenamedPane, decode_manifest,
    encode_manifest,
};
pub use materialize::{Outcome, materialize};
pub use plan::{Desktop, Node, Plan, decode_plan, encode_plan, initial_plan};
