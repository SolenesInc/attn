#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReopenBranchKey {
    pub repository: String,
    pub branch: String,
}
