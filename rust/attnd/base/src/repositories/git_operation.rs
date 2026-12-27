use std::time::SystemTime;

use attn_protocol::GitOperation;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitOperationPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitOperation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
}

/// A git operation that the app shows while it runs. End it with `finish` on every path.
#[must_use = "the app shows the operation until it is finished"]
pub struct RunningGitOperation {
    pub operation: GitOperation,
    pub profiles: Vec<String>,
    pub started_at: SystemTime,
}
