use serde::{Deserialize, Serialize};

use super::opt::zero;
use super::{Error, Message};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ElicitationCompleteMessage {
    #[serde(deserialize_with = "zero")]
    pub mcp_server_name: String,
    #[serde(deserialize_with = "zero")]
    pub elicitation_id: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

impl Message {
    pub fn elicitation_complete(&self) -> Result<ElicitationCompleteMessage, Error> {
        self.view_of("system/elicitation_complete")
    }
}
