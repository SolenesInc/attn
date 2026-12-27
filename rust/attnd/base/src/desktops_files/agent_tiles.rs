/// The session is empty for a profile's own place, and so is the desktop when nothing is open.
#[derive(Clone, Default)]
pub struct AgentLocation {
    pub session: String,
    pub profile: String,
    pub desktop: String,
    pub pane: String,
}

pub struct AgentTile {
    pub id: String,
    pub kind: String,
    pub params: String,
    pub session: String,
}
