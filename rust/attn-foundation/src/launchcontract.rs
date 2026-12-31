use attn_protocol::SavedPath;
use attn_rt::golang::{quote, zero_if_null};
use serde::{Deserialize, Serialize};

/// A stored route is text, because an empty or unknown one is still read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalRoute {
    User,
    Reviewer,
    Bypass,
}

impl ApprovalRoute {
    /// None for a route that attn does not know.
    pub fn read(text: &str) -> Option<ApprovalRoute> {
        Some(match text {
            "user" => ApprovalRoute::User,
            "reviewer" => ApprovalRoute::Reviewer,
            "bypass" => ApprovalRoute::Bypass,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalRoute::User => "user",
            ApprovalRoute::Reviewer => "reviewer",
            ApprovalRoute::Bypass => "bypass",
        }
    }

    pub fn reviewer_in_loop(self) -> bool {
        self == ApprovalRoute::Reviewer
    }

    pub fn resolve(
        yolo_mode: bool,
        auto_approve: bool,
        unattended: &UnattendedLaunchSpec,
    ) -> ApprovalRoute {
        if !unattended.is_zero() {
            ApprovalRoute::Reviewer
        } else if yolo_mode {
            ApprovalRoute::Bypass
        } else if auto_approve {
            ApprovalRoute::Reviewer
        } else {
            ApprovalRoute::User
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreparedLaunchAttempt {
    pub executable: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub args: Vec<String>,
    #[serde(deserialize_with = "zero_if_null")]
    pub env: Vec<String>,
    pub cwd: SavedPath,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cleanup_dir: String,
    pub shell_path: String,
}

pub const APPROVAL_AUTO: &str = "auto";
pub const APPROVAL_AUTO_REVIEW: &str = "auto_review";
pub const TRUST_CONFIGURED_DIRECTORY: &str = "configured_directory";
pub const RECOVERY_ADOPT_OR_RESTART_FRESH: &str = "adopt_or_restart_fresh";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnattendedLaunchSpec {
    #[serde(rename = "driver")]
    pub agent: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub advisor: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub executable: String,
    pub approval_product_mode: String,
    pub approval_driver_mode: String,
    pub directory_trust: String,
    pub recovery: String,
}

impl UnattendedLaunchSpec {
    pub fn is_zero(&self) -> bool {
        *self == UnattendedLaunchSpec::default()
    }

    pub fn with_legacy_defaults(mut self) -> UnattendedLaunchSpec {
        if self.agent.trim().is_empty() {
            return self;
        }
        if self.directory_trust.is_empty() {
            self.directory_trust = TRUST_CONFIGURED_DIRECTORY.into();
        }
        if self.recovery.is_empty() {
            self.recovery = RECOVERY_ADOPT_OR_RESTART_FRESH.into();
        }
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        let unsupported = |what: &str, value: &str| {
            Err(format!("unsupported unattended {what} {}", quote(value)))
        };
        if self.agent.trim().is_empty() {
            return Err("unattended launch agent is required".into());
        }
        if self.approval_product_mode != APPROVAL_AUTO {
            return unsupported("product approval mode", &self.approval_product_mode);
        }
        if ![APPROVAL_AUTO, APPROVAL_AUTO_REVIEW].contains(&&self.approval_driver_mode[..]) {
            return unsupported("driver approval mode", &self.approval_driver_mode);
        }
        if self.directory_trust != TRUST_CONFIGURED_DIRECTORY {
            return unsupported("directory trust", &self.directory_trust);
        }
        if self.recovery != RECOVERY_ADOPT_OR_RESTART_FRESH {
            return unsupported("recovery policy", &self.recovery);
        }
        Ok(())
    }
}
