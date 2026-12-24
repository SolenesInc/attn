use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Descriptor {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plugin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub executable: String,
    pub health: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub model_pin: bool,
    pub effort_pin: bool,
}

pub const HEALTH_HEALTHY: &str = "healthy";
pub const HEALTH_UNHEALTHY: &str = "unhealthy";
pub const HEALTH_UNKNOWN: &str = "unknown";
