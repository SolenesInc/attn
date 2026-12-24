use serde::{Deserialize, Serialize};

use super::Message;
use super::opt::zero_list;
use super::opt::{Float, Null, present, zero};

pub const ASSISTANT_ERROR_AUTHENTICATION_FAILED: &str = "authentication_failed";
pub const ASSISTANT_ERROR_OAUTH_ORG_NOT_ALLOWED: &str = "oauth_org_not_allowed";
pub const ASSISTANT_ERROR_ACCOUNT_ON_HOLD: &str = "account_on_hold";
pub const ASSISTANT_ERROR_VERIFICATION_REQUIRED: &str = "verification_required";
pub const ASSISTANT_ERROR_BILLING_ERROR: &str = "billing_error";
pub const ASSISTANT_ERROR_RATE_LIMIT: &str = "rate_limit";
pub const ASSISTANT_ERROR_OVERLOADED: &str = "overloaded";
pub const ASSISTANT_ERROR_INVALID_REQUEST: &str = "invalid_request";
pub const ASSISTANT_ERROR_MODEL_NOT_FOUND: &str = "model_not_found";
pub const ASSISTANT_ERROR_SERVER_ERROR: &str = "server_error";
pub const ASSISTANT_ERROR_UNKNOWN: &str = "unknown";
pub const ASSISTANT_ERROR_MAX_OUTPUT_TOKENS: &str = "max_output_tokens";
pub const ASSISTANT_ERROR_CLOUD_CREDENTIAL_ERROR: &str = "cloud_credential_error";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct APIRetryMessage {
    #[serde(deserialize_with = "zero")]
    pub attempt: i64,
    #[serde(deserialize_with = "zero")]
    pub max_retries: i64,
    #[serde(deserialize_with = "zero")]
    pub retry_delay_ms: Float,
    pub error_status: Null<i64>,
    #[serde(deserialize_with = "zero")]
    pub error: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub no_response: Option<APIRetryNoResponse>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub usage_limit: Option<APIRetryUsageLimit>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct APIRetryNoResponse {
    #[serde(deserialize_with = "zero")]
    pub waited_ms: Float,
    #[serde(deserialize_with = "zero")]
    pub retry_wait_ms: Float,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct APIRetryUsageLimit {
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub rate_limit_type: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub resets_at: Float,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthStatusMessage {
    #[serde(rename = "isAuthenticating", deserialize_with = "zero")]
    pub is_authenticating: bool,
    #[serde(deserialize_with = "zero_list")]
    pub output: Vec<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimitEvent {
    #[serde(deserialize_with = "zero")]
    pub rate_limit_info: RateLimitInfo,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimitInfo {
    #[serde(deserialize_with = "zero")]
    pub status: String,
    #[serde(
        rename = "resetsAt",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub resets_at: Option<Float>,
    #[serde(
        rename = "rateLimitType",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub rate_limit_type: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub utilization: Option<Float>,
    #[serde(
        rename = "overageStatus",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_status: Option<String>,
    #[serde(
        rename = "overageResetsAt",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_resets_at: Option<Float>,
    #[serde(
        rename = "overageDisabledReason",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_disabled_reason: Option<String>,
    #[serde(
        rename = "isUsingOverage",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub is_using_overage: Option<bool>,
    #[serde(
        rename = "overageInUse",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_in_use: Option<bool>,
    #[serde(
        rename = "overageEnabled",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage_enabled: Option<bool>,
    #[serde(
        rename = "surpassedThreshold",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub surpassed_threshold: Option<Float>,
    #[serde(
        rename = "limitScope",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit_scope: Option<String>,
    #[serde(
        rename = "errorCode",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub error_code: Option<String>,
    #[serde(
        rename = "canUserPurchaseCredits",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub can_user_purchase_credits: Option<bool>,
    #[serde(
        rename = "hasChargeableSavedPaymentMethod",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub has_chargeable_saved_payment_method: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelFallbackMessage {
    #[serde(deserialize_with = "zero")]
    pub trigger: String,
    #[serde(deserialize_with = "zero")]
    pub original_model: String,
    #[serde(deserialize_with = "zero")]
    pub fallback_model: String,
    #[serde(deserialize_with = "zero")]
    pub content: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelRefusalFallbackMessage {
    #[serde(deserialize_with = "zero")]
    pub trigger: String,
    #[serde(deserialize_with = "zero")]
    pub direction: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(deserialize_with = "zero")]
    pub original_model: String,
    #[serde(deserialize_with = "zero")]
    pub fallback_model: String,
    pub request_id: Null<String>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub api_refusal_category: Null<String>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub api_refusal_explanation: Null<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub retracted_message_uuids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub refused_user_message_uuid: Null<String>,
    #[serde(deserialize_with = "zero")]
    pub content: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelRefusalNoFallbackMessage {
    #[serde(deserialize_with = "zero")]
    pub original_model: String,
    pub request_id: Null<String>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub api_refusal_category: Null<String>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub api_refusal_explanation: Null<String>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub refused_user_message_uuid: Null<String>,
    #[serde(deserialize_with = "zero")]
    pub content: String,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionWritesLostMessage {
    #[serde(deserialize_with = "zero")]
    pub error_code: String,
    #[serde(deserialize_with = "zero_list")]
    pub lost: Vec<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub transcript_session_ids: Option<Vec<String>>,
    #[serde(deserialize_with = "zero")]
    pub uuid: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
}

impl Message {
    pub fn api_retry(&self) -> Option<APIRetryMessage> {
        self.view_of("system/api_retry").ok()
    }

    pub fn auth_status(&self) -> Option<AuthStatusMessage> {
        self.view_of("auth_status").ok()
    }

    pub fn rate_limit_event(&self) -> Option<RateLimitEvent> {
        self.view_of("rate_limit_event").ok()
    }

    pub fn model_fallback(&self) -> Option<ModelFallbackMessage> {
        self.view_of("system/model_fallback").ok()
    }

    pub fn model_refusal_fallback(&self) -> Option<ModelRefusalFallbackMessage> {
        self.view_of("system/model_refusal_fallback").ok()
    }

    pub fn model_refusal_no_fallback(&self) -> Option<ModelRefusalNoFallbackMessage> {
        self.view_of("system/model_refusal_no_fallback").ok()
    }

    pub fn session_writes_lost(&self) -> Option<SessionWritesLostMessage> {
        self.view_of("system/session_writes_lost").ok()
    }
}
