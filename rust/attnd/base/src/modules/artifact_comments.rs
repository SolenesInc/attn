use serde::Serialize;

/// What an artifact's /events stream says of who receives comments on it: a name, or why nobody does.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReceiverSaid {
    To(String),
    None(String),
}
