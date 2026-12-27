use attn_foundation::command::HandlerError;
use attn_foundation::who::MemberKey;
use attn_protocol::Session;

pub const PLACED: &str = "placed";

pub type Result<T> = std::result::Result<T, HandlerError>;

/// Who reads a mailbox now, and which crew member starts for it.
#[derive(Default)]
pub struct Recipient {
    pub holder: Option<Session>,
    pub member: Option<MemberKey>,
}
