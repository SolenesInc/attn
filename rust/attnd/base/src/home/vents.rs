use attn_store::LaunchIntent;

pub const VENTS_UPDATED: &str = "vents_updated";

/// What a session was told about vents when it launched, and what it runs with.
#[derive(Default)]
pub struct VentLaunch {
    pub vent: bool,
    pub tool_vents: bool,
    pub experimental: Vec<String>,
}

impl VentLaunch {
    pub fn apply_to(self, intent: &mut LaunchIntent) {
        intent.vent = self.vent;
        intent.tool_vents = self.tool_vents;
        intent.experimental = self.experimental;
    }
}
