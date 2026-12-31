use attn_git::Result;
use attn_protocol::SavedPath;
use attn_rt::CancelCtx;
use tokio::sync::OnceCell;

/// What a profile may see and touch. It reads once which profiles worked where.
pub struct WorktreeAccess {
    pub ctx: CancelCtx,
    /// "" when nobody is named.
    pub profile: String,
    pub worked: OnceCell<Result<Vec<WorkedDirectory>>>,
}

pub struct WorkedDirectory {
    pub profile: String,
    pub directory: SavedPath,
}
