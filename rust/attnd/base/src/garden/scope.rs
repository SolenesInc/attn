use attn_garden::profiles::Profile;
use attn_protocol::ProfileRef;
use attn_rt::golang::quote;

/// Who a request comes from, and the seeds and the member that it names. An empty field names nothing.
#[derive(Debug, Clone, Default)]
pub struct Scope<P = ProfileRef> {
    pub session: String,
    pub profile: P,
    pub seed: String,
    pub to_seed: String,
    pub part_of: String,
    pub discovered_from: String,
    pub plot: String,
    pub member: String,
}

impl Scope {
    pub fn resolved_to<P>(self, profile: P) -> Scope<P> {
        Scope {
            session: self.session,
            profile,
            seed: self.seed,
            to_seed: self.to_seed,
            part_of: self.part_of,
            discovered_from: self.discovered_from,
            plot: self.plot,
            member: self.member,
        }
    }
}

pub fn named(profile: &Profile) -> String {
    format!("{} ({})", quote(&profile.name), profile.id)
}
