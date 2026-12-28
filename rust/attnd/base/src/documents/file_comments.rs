use attn_foundation::who::Party;

/// What the user wrote about a file away from the computer.
#[derive(Clone)]
pub struct FileComment {
    /// Names the comment for good, so that one sent again stays one comment.
    pub id: String,
    pub text: String,
    /// The part of the file that it is about, or empty for the whole file.
    pub passage: String,
    /// Whether the user saw the whole file, with the passage in it once.
    pub is_passage_unique: bool,
}

pub struct Commented {
    pub sent_to: Vec<String>,
    pub is_on_passage: bool,
    pub is_on_file: bool,
}

/// An agent that takes part in the Collab of a document.
#[derive(Clone)]
pub struct Participant {
    pub profile_id: String,
    pub session_id: String,
    /// The crew member that the session runs, or empty.
    pub member: String,
}

pub struct CommentReceiver {
    pub party: Party,
    pub name: String,
}
