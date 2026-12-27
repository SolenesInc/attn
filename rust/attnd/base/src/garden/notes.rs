use attn_garden::garden::LinkedDocument;
use attn_protocol::SessionID;

/// An entry that somebody asks to add to a seed's log.
#[derive(Debug, Default)]
pub struct NewNote<'a> {
    pub body: &'a str,
    /// The empty string for a plain note.
    pub kind: &'a str,
    pub document: Option<LinkedDocument>,
    pub attention_requested: bool,
    pub cause: SessionID,
}
