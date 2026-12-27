use attn_foundation::command::HandlerError;

use crate::sessions::session_resolve::NotOneSession;

pub enum NoPeek {
    NotOne(NotOneSession),
    Asleep,
    Failed(HandlerError),
}

impl From<NotOneSession> for NoPeek {
    fn from(err: NotOneSession) -> NoPeek {
        NoPeek::NotOne(err)
    }
}
