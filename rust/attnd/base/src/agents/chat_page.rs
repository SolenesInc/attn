use attn_protocol::{
    ChatFileDiffMessage, ChatPointFilesMessage, ChatRowsMessage, ChatTreeMessage, Command,
};

/// What a viewer reads of a chat in one deflated page.
pub enum PageAsked {
    Rows(ChatRowsMessage),
    Tree(ChatTreeMessage),
    Files(ChatPointFilesMessage),
    FileDiff(ChatFileDiffMessage),
}

impl PageAsked {
    pub fn session(&self) -> &str {
        match self {
            PageAsked::Rows(m) => m.session_id.as_str(),
            PageAsked::Tree(m) => m.session_id.as_str(),
            PageAsked::Files(m) => m.session_id.as_str(),
            PageAsked::FileDiff(m) => m.session_id.as_str(),
        }
    }

    pub fn request(&self) -> &str {
        match self {
            PageAsked::Rows(m) => m.request_id.as_deref().unwrap_or_default(),
            PageAsked::Tree(m) => &m.request_id,
            PageAsked::Files(m) => &m.request_id,
            PageAsked::FileDiff(m) => &m.request_id,
        }
    }

    pub fn command(&self) -> &'static str {
        match self {
            PageAsked::Rows(_) => ChatRowsMessage::CMD,
            PageAsked::Tree(_) => ChatTreeMessage::CMD,
            PageAsked::Files(_) => ChatPointFilesMessage::CMD,
            PageAsked::FileDiff(_) => ChatFileDiffMessage::CMD,
        }
    }
}
