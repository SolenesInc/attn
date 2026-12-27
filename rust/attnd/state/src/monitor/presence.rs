use std::time::SystemTime;

/// What one app last told of its user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientPresence {
    pub visible: bool,
    pub dashboard_visible: bool,
    pub last_input_at: Option<SystemTime>,
    pub locked_at: Option<SystemTime>,
}
