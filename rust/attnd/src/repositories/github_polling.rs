use attn_foundation::config;

const OPT_IN_ENV: &str = "ATTN_GITHUB_POLLING";

/// Why this daemon leaves GitHub alone, if it does.
pub fn off_reason() -> Option<String> {
    let instance = config::instance();
    if instance.is_empty() || opted_in() || mock_url().is_some() {
        return None;
    }
    Some(format!(
        "GitHub polling is off for instance {instance}. Start its daemon with {OPT_IN_ENV}=on to poll with your gh credentials."
    ))
}

pub fn env(name: &str) -> Option<String> {
    let value = std::env::var_os(name)?;
    let value = value.to_string_lossy().trim().to_string();
    (!value.is_empty()).then_some(value)
}

pub fn mock_url() -> Option<String> {
    env("ATTN_MOCK_GH_URL")
}

fn opted_in() -> bool {
    let asked = env(OPT_IN_ENV).unwrap_or_default().to_lowercase();
    matches!(&asked[..], "1" | "on" | "true" | "yes")
}
