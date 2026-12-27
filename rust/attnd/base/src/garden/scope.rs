use attn_garden::profiles::Profile;
use attn_rt::golang::quote;

/// Who a request comes from, and the seeds and the member that it names. An empty field names nothing.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub session: String,
    pub profile: String,
    pub seed: String,
    pub to_seed: String,
    pub part_of: String,
    pub discovered_from: String,
    pub plot: String,
    pub member: String,
}

pub fn named(profile: &Profile) -> String {
    format!("{} ({})", quote(&profile.name), profile.id)
}
