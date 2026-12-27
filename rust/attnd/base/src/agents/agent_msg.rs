use attn_protocol::Session;
use attn_rt::golang::text::equal_fold;

/// Whether an agent reads what attn types there. A shell would run it.
pub fn reads_inbox_doorbells(session: &Session) -> bool {
    !equal_fold(session.agent.trim(), "shell")
}
